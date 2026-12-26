#!/usr/bin/env python3
# Writes metal_shaders.h: two of upstream's test shaders
# (tests/metal/test_shaders.h) as the metallib files metal.c loads, so building
# the fixtures needs no LLVM tools. Run it again if the shaders change.
import pathlib, re, struct, subprocess

here = pathlib.Path(__file__).resolve().parent
shaders = (here / "../../../tests/metal/test_shaders.h").read_text()

def metallib(name, stage):
    text = re.search(name + r' = R"air\((.*?)\)air"', shaders, re.S).group(1)
    code = subprocess.run(["llvm-as-18", "-", "-o", "-"], input=text.encode(), capture_output=True, check=True).stdout
    entry = b"NAME" + struct.pack("<H", 6) + b"main0\0" + b"TYPE" + struct.pack("<HB", 1, stage)
    entry += b"OFFT" + struct.pack("<H", 24) + bytes(24) + b"MDSZ" + struct.pack("<HQ", 8, len(code)) + b"ENDT"
    # A function count, then each entry led by its size.
    listing = struct.pack("<II", 1, len(entry) + 4) + entry
    out = bytearray(0x58) + listing + code
    out[0:4] = b"MTLB"
    for at, value in ((0x10, len(out)), (0x18, 0x58), (0x20, len(listing) - 4), (0x48, 0x58 + len(listing)), (0x50, len(code))):
        out[at:at + 8] = struct.pack("<Q", value)
    return bytes(out)

lines = ["// Made by metal_shaders.py from upstream's test shaders.", ""]
for symbol, name, stage in (("kVertexLibrary", "kVertexShader", 0), ("kFragmentLibrary", "kTintFragmentShader", 1)):
    data = metallib(name, stage)
    rows = [", ".join(str(b) for b in data[i:i + 24]) for i in range(0, len(data), 24)]
    lines += ["static const unsigned char %s[] = {" % symbol] + ["    %s," % row for row in rows] + ["};", ""]
(here / "metal_shaders.h").write_text("\n".join(lines))
