#!/usr/bin/env python3
"""Let a program built against a newer glibc start on this system's older one.

Usage: allow-older-glibc.py PROGRAM GLIBC_VERSION   (such as: dx 2.35)

Dioxus's ready-made `dx` is built with glibc 2.39, but all it takes from it are weak symbols that
Rust's standard library does without where they are missing (pidfd_spawnp, pidfd_getpid). glibc
still refuses to start the program unless the version itself is marked weak too, which linkers do
not do. This marks it. It stops with an error, changing nothing, when any symbol of a newer
version is really needed.
"""
import struct
import sys

SHT_DYNSYM, SHT_GNU_VERNEED, SHT_GNU_VERSYM = 11, 0x6FFFFFFE, 0x6FFFFFFF
VER_FLG_WEAK, STB_WEAK = 2, 2


def main(path, newest):
    limit = tuple(int(n) for n in newest.split("."))
    data = bytearray(open(path, "rb").read())
    if data[:6] != b"\x7fELF\x02\x01":
        sys.exit(f"{path} is not a 64-bit little-endian ELF program")
    (table,), (size, count) = struct.unpack_from("<Q", data, 40), struct.unpack_from("<HH", data, 58)
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, table + i * size) for i in range(count)]
    by_type = {section[1]: section for section in sections}
    symbols, needs, versions = by_type[SHT_DYNSYM], by_type[SHT_GNU_VERNEED], by_type[SHT_GNU_VERSYM]

    def text(section, at):
        start = sections[section[6]][4] + at
        return data[start : data.index(0, start)].decode()

    newer = {}  # version index: where its flags are, its name
    entry = needs[4]
    while True:
        _, _, _, first, following = struct.unpack_from("<HHIII", data, entry)
        version = entry + first
        while True:
            _, _, index, name, step = struct.unpack_from("<IHHII", data, version)
            name = text(needs, name)
            if name.startswith("GLIBC_") and tuple(int(n) for n in name[6:].split(".")) > limit:
                newer[index & 0x7FFF] = (version + 4, name)
            if not step:
                break
            version += step
        if not following:
            break
        entry += following

    for i in range(symbols[5] // 24):
        name, info = struct.unpack_from("<IB", data, symbols[4] + i * 24)
        (index,) = struct.unpack_from("<H", data, versions[4] + i * 2)
        if index & 0x7FFF in newer and info >> 4 != STB_WEAK:
            sys.exit(f"{path} needs {text(symbols, name)} of {newer[index & 0x7FFF][1]}")
    for flags, name in newer.values():
        struct.pack_into("<H", data, flags, VER_FLG_WEAK)
        print(f"{path}: {name} is optional")
    if newer:
        with open(path, "r+b") as file:
            file.write(data)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
