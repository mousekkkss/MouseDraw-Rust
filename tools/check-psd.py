"""Run on the generated examples only. psd-tools parses all structures independently."""
from pathlib import Path
from io import BytesIO
from struct import unpack
from psd_tools import PSDImage
from psd_tools.constants import Resource, Tag

for extension, version in (("psd", 1), ("psb", 2)):
    psd = PSDImage.open(Path(f"synthetic-rgba16.{extension}"))
    assert (psd.width, psd.height, psd.depth) == (17, 9, 16)
    assert len(psd) == 2 and psd[0].name == "蓝色 / 光"
    assert psd[1].is_group() and psd[1][0].name == "透明画层"
    head = psd._record.header
    assert head.version == version and head.channels == 5
    native = psd[0]
    expected = {0: lambda n: n*371, 1: lambda n: 1+n, 2: lambda n: 65535-n,
                -1: lambda n: n*19, -2: lambda n: 65535-n*11}
    seen = set()
    for info, channel in zip(native._record.channel_info, native._channels):
        key = int(info.id)
        data = channel.get_data(17, 9, 16, version)
        assert unpack(">153H", data) == tuple(expected[key](n) for n in range(153))
        seen.add(key)
    assert seen == set(expected)
    title = psd.image_resources.get_data(Resource.ALPHA_NAMES_UNICODE)
    assert title[0].rstrip("\0") == "保护轮廓"
    composite = psd._record.image_data.get_data(head)
    assert unpack(">153H", composite[4]) == tuple(n*191 for n in range(153))
    book = psd.image_resources.get_data(Resource.LAYER_COMPS)
    assert book and book.classID == b"CompList", (extension, book)
    versions = list(book[b"list"])
    assert [x[b"Nm  "].value.rstrip("\0") for x in versions] == ["夜间", "日间"]
    assert versions[0][b"comment"].value.rstrip("\0") == "第一方案"
    assert int(book[b"lastAppliedComp"]) == int(versions[1][b"compID"])
    assert int(versions[0][b"capturedInfo"]) == 15
    metadata = native.tagged_blocks.get_data(Tag.METADATA_SETTING)
    comps = [m.data for m in metadata if m.key == b"cmls"]
    assert len(comps) == 1 and int(comps[0][b"LyrI"]) == 9, (extension, metadata)
    rows = comps[0][b"layerSettings"]
    assert len(rows) == 2 and not rows[0][b"enab"].value and rows[1][b"enab"].value
    assert int(rows[0][b"compList"][0]) == int(versions[0][b"compID"])
    position = rows[0][b"Ofst"]
    assert (int(position[b"Hrzn"]), int(position[b"Vrtc"])) == (-12, 7)
    options = rows[0][b"blendOptions"]
    assert options[b"Md  "].enum == b"Mltp"
    assert abs(3 * float(options[b"Opct"]) - 100) < 1e-10
    print(f"Verified {extension} with a separate decoder")

    # Native tags and both mask planes must be meaningful without reading
    # any of MouseDraw's private records or its compatibility composite.
    drawing = PSDImage.open(Path(f"synthetic-vector.{extension}"))
    assert len(drawing) == 2
    paint, label = drawing[0], drawing[1]
    assert paint.has_vector_mask() and paint.has_mask()
    vector = paint.vector_mask
    assert vector.not_linked and not vector.disabled
    assert len(vector.paths) == 1 and len(vector.paths[0]) == 4
    assert tuple(vector.paths[0][0].anchor) == (0.125, 0.125)
    planes = {}
    for record, channel in zip(paint._record.channel_info, paint._channels):
        if int(record.id) in (-2, -3):
            planes[int(record.id)] = unpack(">2048H", channel.get_data(64, 32, 16, version))
    assert planes[-2][0] == 0 and planes[-2][10 * 64 + 10] == 40003
    assert planes[-3][0] == 40003 and planes[-3][10 * 64 + 10] == 40003
    assert label.kind == "type" and label.text == "Test 文", (
        extension, label.kind, getattr(label, "text", None), list(label.tagged_blocks.keys())
    )
    assert label.transform[4] == 6.5
    runs = label.engine_dict["StyleRun"]
    assert [int(x) for x in runs["RunLengthArray"]] == [4, 3]
    assert len(runs["RunArray"]) == 2
    assert float(runs["RunArray"][0]["StyleSheet"]["StyleSheetData"]["FontSize"]) == 12.0
    print(f"Verified vector mask, user mask and text in {extension}")

    placed = PSDImage.open(Path(f"synthetic-placed.{extension}"))
    assert len(placed) == 2
    assert all(layer.kind == "smartobject" for layer in placed), (
        extension, [layer.kind for layer in placed]
    )
    first, second = [layer.smart_object for layer in placed]
    assert first.kind == second.kind == "data"
    assert first.unique_id == second.unique_id == "7516d94f-ec7f-48a6-a1e8-940dc537fef3"
    assert first.filename == second.filename == "对照.psb"
    assert first.data == second.data and first.data[:6] == b"8BPS\x00\x02"
    child = PSDImage.open(BytesIO(first.data))
    assert (child.width, child.height, child.depth) == (8, 5, 16)
    assert [layer.name for layer in child] == ["原稿", "底稿"]
    planes = child._record.image_data.get_data(child._record.header)
    assert unpack(">40H", planes[0])[2] == 12345
    assert unpack(">40H", planes[3])[2] == 65535
    print(f"Verified two placed layers and their shared PSB source in {extension}")

    tones = PSDImage.open(Path(f"synthetic-adjustments.{extension}"))
    expected = [
        "levels", "curves", "huesaturation", "colorbalance", "blackandwhite", "invert",
        "brightnesscontrast", "exposure", "vibrance", "photofilter", "channelmixer",
        "colorlookup", "posterize", "threshold", "gradientmap", "selectivecolor",
        "colorlookup", "colorlookup",
    ]
    layers = {layer.name: layer for layer in tones}
    kinds = [layers[f"A{cmd}"].kind for cmd in range(78, 96)]
    assert kinds == expected, (extension, kinds)
    assert layers["A78"].master.gamma == 115
    assert tuple(layers["A79"].data.data[1][1]) == (100, 80)
    assert tuple(layers["A80"].master) == (-19, 12, 4)
    assert (layers["A84"].brightness, layers["A84"].contrast) == (21, -32)
    assert layers["A85"].exposure == 0.75
    assert int(layers["A86"].vibrance) == -50
    assert int(layers["A91"].threshold) == 225
    assert layers["A92"].reversed and len(layers["A92"].color_stops) == 2
    print(f"Verified all standard adjustment layer types in {extension}")

    filtered = PSDImage.open(Path(f"synthetic-filters.{extension}"))[0]
    assert filtered.kind == "smartobject" and filtered.smart_object.kind == "data"
    source = PSDImage.open(BytesIO(filtered.smart_object.data))
    planes = source._record.image_data.get_data(source._record.header)
    assert unpack(">77H", planes[2])[3 * 11 + 2] == 59987
    settings = filtered.tagged_blocks.get_data(b"SoLd").data[b"filterFX"]
    assert settings.classID == b"filterFXStyle"
    assert settings[b"enab"].value and not settings[b"filterMaskEnable"].value
    chain = settings[b"filterFXList"]
    assert len(chain) == 3
    assert chain[0][b"Fltr"].classID == b"GsnB"
    assert float(chain[0][b"Fltr"][b"Rds "]) == 2.75
    assert chain[1][b"Fltr"].classID == b"Lvls"
    levels = chain[1][b"Fltr"][b"Adjs"][0]
    assert levels[b"Chnl"][0].enum == b"Cmps"
    assert [int(n) for n in levels[b"Inpt"]] == [12, 244]
    assert int(chain[2][b"filterID"]) == int.from_bytes(b"Invr", "big")
    assert not chain[2][b"enab"].value
    options = chain[2][b"blendOptions"]
    assert options[b"Md  "].enum == b"Mltp"
    assert abs(3 * float(options[b"Opct"]) - 100) < 1e-10
    print(f"Verified the editable filter sequence and its unfiltered source in {extension}")
