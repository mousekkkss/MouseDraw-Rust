"""Run on the generated examples only. psd-tools parses all structures independently."""
from pathlib import Path
from struct import unpack
from psd_tools import PSDImage
from psd_tools.constants import Resource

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
    print(f"Verified {extension} with a separate decoder")
