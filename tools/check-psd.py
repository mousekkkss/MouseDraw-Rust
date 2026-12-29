"""Run on the generated examples only. psd-tools parses all structures independently."""
from pathlib import Path
from io import BytesIO
from struct import unpack
from psd_tools import PSDImage
from psd_tools.constants import Resource, Tag
from psd_tools.psd.descriptor import DescriptorBlock
from psd_tools.psd.patterns import Pattern, Patterns


def size(stream):
    return unpack(">I", stream.read(4))[0]


def check_pattern(tile):
    channels = tile.data.channels
    assert len(channels) == 26 and channels[0].depth == 16
    assert unpack(">3H", channels[0].get_data()) == (1, 417, 61234)
    assert unpack(">3H", channels[25].get_data()) == (0, 5555, 65535)


with Path("synthetic-library.grd").open("rb") as stream:
    assert stream.read(6) == b"8BGR\x00\x05"
    ramps = DescriptorBlock.read(stream)[b"GrdL"]
    assert len(ramps) == 1 and not stream.read(1)
    ramp = ramps[0][b"Grad"]
    assert int(ramp[b"Clrs"][0][b"Mdpn"]) == 78
    assert round(float(ramp[b"Clrs"][0][b"Clr "][b"Grn "]) * 257) == 55878
    assert float(ramp[b"Trns"][1][b"Opct"]) == 31.25

with Path("synthetic-library.pat").open("rb") as stream:
    assert stream.read(6) == b"8BPT\x00\x01" and size(stream) == 1
    check_pattern(Pattern.read(stream))
    assert stream.read(8) == b"8BIMphry"
    DescriptorBlock.read(BytesIO(stream.read(size(stream))))
    assert not stream.read(1)

with Path("synthetic-library.asl").open("rb") as stream:
    assert stream.read(8) == b"\x00\x028BSL\x00\x03"
    patterns = Patterns.read(BytesIO(stream.read(size(stream))))
    assert len(patterns) == 1 and size(stream) == 3
    check_pattern(patterns[0])
    for part in ("Full", "Blend", "Effects"):
        block = BytesIO(stream.read(size(stream)))
        header = DescriptorBlock.read(block)
        assert header[b"Nm  "].value.rstrip("\0") == f"样式 {part}"
        model = DescriptorBlock.read(block)
        assert (b"Lefx" in model) == (part != "Blend")
        assert (b"blendOptions" in model) == (part != "Effects")
        if part != "Blend":
            fx = model[b"Lefx"]
            assert fx[b"patternFill"][b"Ptrn"][b"Idnt"].value.rstrip("\0") == patterns[0].pattern_id
            assert float(fx[b"dropShadowMulti"][0][b"Dstn"]) == 8.25
        if part != "Effects":
            blend = model[b"blendOptions"]
            assert blend[b"Md  "].enum == b"Mltp"
            assert abs(float(blend[b"fillOpacity"]) * 3 - 200) < 1e-9
        assert block.read() in (b"", b"\0", b"\0\0", b"\0\0\0")
    assert not stream.read(1)
print("Verified GRD, PAT and complete, effects-only and blend-only ASL styles independently")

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
    channels = psd.image_resources.get_data(1077).alpha_channels
    assert len(channels) == 1, (extension, channels)
    spot = channels[0]
    assert (int(spot.mode), spot.color_space, spot.opacity) == (2, 0, 48)
    assert (spot.c1, spot.c2, spot.c3) == tuple(c * 257 for c in (32, 114, 209))
    assert list(psd.image_resources.get_data(1053)) == [28]
    grid = psd.image_resources.get_data(1032)
    assert (grid.horizontal, grid.vertical) == (384, 640)
    assert list(grid.data) == [(100, 0), (176, 1)]
    pages = psd.image_resources.get_data(1050)
    assert pages.version == 6 and len(pages.data.items) == 2
    icon, caption = pages.data.items
    assert (icon.origin, icon.associated_id, icon.slice_type) == (1, 9, 1)
    assert tuple(icon.bbox) == (2, 1, 11, 6)
    assert (icon.name, icon.alt_tag, icon.url) == ("图标", "示例", "#icon")
    assert (icon.alpha, icon.red, icon.green, icon.blue) == (255, 131, 28, 201)
    assert (caption.slice_type, caption.cell_text) == (0, "图注")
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

    drawing = PSDImage.open(Path(f"synthetic-shape.{extension}"))
    paths = drawing.image_resources
    first = paths[Resource.PATH_INFO_0]
    second = paths[Resource.PATH_INFO_1]
    assert first.name != second.name and paths.get_data(Resource.CLIPPING_PATH_NAME) == second.name
    assert len(first.data) % 26 == 0 and unpack(">HH", first.data[52:56]) == (0, 4)
    work = paths[Resource.WORKING_PATH].data
    assert len(work) % 26 == 0 and unpack(">HH", work[52:56]) == (3, 2)
    names = drawing._record.layer_and_mask_information.tagged_blocks.get_data(b"pths")[b"pathList"]
    assert [item[b"pathUnicodeName"].value.rstrip("\0") for item in names] == ["前景", "背景"]
    print(f"Verified working, clipping and named paths in {extension}")
    shape = drawing[0]
    assert shape.kind == "shape" and shape.has_vector_mask() and not shape.has_mask(), (
        extension, shape.kind, list(shape.tagged_blocks.keys())
    )
    assert tuple(shape.vector_mask.paths[0][1].leaving) == (0.5, 0.96875)
    assert shape.stroke.enabled and shape.stroke.fill_enabled and shape.stroke.line_width == 3.25
    stroke = shape.tagged_blocks.get_data(Tag.VECTOR_STROKE_DATA)
    assert float(stroke[b"strokeStyleContent"][b"Clr "][b"Grn "]) == 102.0
    fill = shape.tagged_blocks.get_data(Tag.VECTOR_STROKE_CONTENT_DATA)
    assert float(fill[b"Clr "][b"Bl  "]) == 204.0
    print(f"Verified editable vector fill and outline in {extension}")
    rounded = drawing[1]
    assert rounded.kind == "shape" and not rounded.stroke.enabled and rounded.stroke.fill_enabled
    origin = rounded.tagged_blocks.get_data(b"vogk")[b"keyDescriptorList"][0]
    assert int(origin[b"keyOriginType"]) == 2
    assert float(origin[b"keyOriginRRectRadii"][b"topLeft"]) == 1.5
    assert float(origin[b"keyOriginShapeBBox"][b"Rght"]) == 32.0
    assert [float(origin[b"Trnf"][k]) for k in (b"tx", b"ty")] == [16.0, 8.0]
    ink = rounded.tagged_blocks.get_data(Tag.VECTOR_STROKE_CONTENT_DATA)
    assert ink[b"Type"].enum == b"Lnr " and ink[b"Algn"].value
    assert float(ink[b"Angl"]) == -13.25
    assert [float(node[b"Opct"]) for node in ink[b"Grad"][b"Trns"]] == [37.5, 37.5]
    print(f"Verified a live rounded rectangle with precise fill opacity in {extension}")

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

    design = PSDImage.open(Path(f"synthetic-appearance.{extension}"))
    assert [layer.name for layer in design] == ["Solid", "Gradient", "Pattern"]
    solid, gradient, pattern = design
    color = solid.tagged_blocks.get_data(b"SoCo")[b"Clr "]
    assert [round(float(color[key]) * 257) for key in (b"Rd  ", b"Grn ", b"Bl  ")] == [167, 3030, 62201]
    recipe = gradient.tagged_blocks.get_data(b"GdFl")
    assert recipe[b"Type"].enum == b"Rflc" and recipe[b"Rvrs"].value
    nodes = recipe[b"Grad"][b"Clrs"]
    assert int(nodes[0][b"Mdpn"]) == 78 and int(nodes[1][b"Lctn"]) == 4096
    assert float(recipe[b"Grad"][b"Trns"][1][b"Opct"]) == 31.25
    linked = pattern.tagged_blocks.get_data(b"PtFl")
    assert abs(float(linked[b"Scl "]) - 200) < 1e-10
    assert abs(float(linked[b"Angl"]) - 45) < 1e-10
    assert float(linked[b"phase"][b"Hrzn"]) == 2
    fx = pattern.tagged_blocks.get_data(b"lmfx")
    shadows = fx[b"dropShadowMulti"]
    assert len(shadows) == 2 and shadows[0][b"enab"].value and not shadows[1][b"enab"].value
    assert float(shadows[0][b"Dstn"]) == 8.25
    assert round(float(shadows[0][b"Clr "][b"Grn "]) * 257) == 499
    assert float(fx[b"FrFX"][b"Sz  "]) == 3.5
    sheet = design._record.layer_and_mask_information.tagged_blocks.get_data(b"Patt")
    assert len(sheet) == 1
    tile = sheet[0]
    refs = [linked[b"Ptrn"], fx[b"patternFill"][b"Ptrn"]]
    assert all(ref[b"Idnt"].value.rstrip("\0") == tile.pattern_id for ref in refs)
    check_pattern(tile)
    meta = pattern.tagged_blocks.get_data(Tag.METADATA_SETTING)
    states = [m.data for m in meta if m.key == b"cmls"][0][b"layerSettings"]
    assert not states[0][b"Lefx"][b"masterFXSwitch"].value
    assert float(states[1][b"Lefx"][b"dropShadowMulti"][0][b"Dstn"]) == 8.25
    gates = states[1][b"blendOptions"][b"Blnd"]
    assert gates[0][b"Chnl"][0].enum == b"Bl  "
    assert [int(gates[0][k]) for k in [b"SrcB", b"Srcl", b"SrcW", b"Srcm"]] == [3, 24, 166, 195]
    print(f"Verified fills, shared 16-bit patterns, styles and layer comp effects in {extension}")
