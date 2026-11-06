#!/usr/bin/env python3
"""Read-only recovery of IT9220 KernelImg's compressed initialized RAM.

The bounds are for dump/hello-20261106-092734/kernel.bin, including DHTB.
The decoder follows the Thumb routine at 0x8191d898 instruction for instruction.
No hardware access, executable output or firmware modifications.
"""
import argparse
from pathlib import Path
import struct

FILE_BASE = 0x80E65E00
SCATTER_HEADER = 0x8191D890


def decode(data, source, size):
    output = bytearray()
    cursor = source

    def byte():
        nonlocal cursor
        value = data[cursor]
        cursor += 1
        return value

    while len(output) < size:
        control = byte()
        literals = (control & 3) or byte()
        match = (control >> 4) or byte()
        if literals < 1:
            raise ValueError("invalid literal count")
        for _ in range(literals - 1):
            output.append(byte())
        if match:
            distance = byte()
            high = control & 12
            distance += (byte() << 8) if high == 12 else high << 6
            if not 0 < distance <= len(output):
                raise ValueError("invalid back reference")
            for _ in range(match + 2):
                output.append(output[-distance])
        if len(output) > size:
            raise ValueError("decompressed output exceeds scatter size")
    return bytes(output), cursor


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--output", type=Path,
                        help="optional decompressed RAM data (not a boot image)")
    args = parser.parse_args()
    image = args.image.read_bytes()
    header = SCATTER_HEADER - FILE_BASE
    start, end = struct.unpack_from("<II", image, header)
    start += header
    end += header
    if end - start != 11 * 16:
        raise ValueError("unexpected stock scatter table")
    records = list(struct.iter_unpack("<IIII", image[start:end]))
    for source, dest, size, function in records:
        print(f"source={source:#010x} dest={dest:#010x} "
              f"size={size:#x} function={function:#010x}")
    source, dest, size, function = records[0]
    if (dest, size, function) != (0x81C20000, 0x6E884, 0x8191D898):
        raise ValueError("this is not the verified phone-dump scatter layout")
    ram, consumed = decode(image, source - FILE_BASE, size)
    print(f"RAM {dest:#010x}..{dest + len(ram):#010x}; "
          f"compressed end={FILE_BASE + consumed:#010x}")
    print("Analog device table (id, max, value, correction, scale, callback):")
    for index in range(7):
        values = struct.unpack_from("<IIIIII", ram, 0x21D8 + index * 24)
        print(" ", tuple(hex(value) for value in values))
    if args.output:
        args.output.write_bytes(ram)


if __name__ == "__main__":
    main()
