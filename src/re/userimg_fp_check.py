#!/usr/bin/env python3
"""Reject UserImg ELF instructions using FP registers absent from stock context save.

Read-only ELF32/ARM check. Requires Capstone (available in the pinned kernel
shell). Uses STT_FUNC extents and ARM $a/$t/$d mapping symbols so constants in
.text are not disassembled as instructions. Does not authorize device writes.
"""
import argparse
import bisect
import json
from pathlib import Path
import re
import struct

import capstone as cs
from capstone import arm_const


HIGH_FP = re.compile(r"\b(?:d(?:1[6-9]|2[0-9]|3[01])|q[0-9]+)\b", re.I)


def inspect(path):
    data = Path(path).read_bytes()
    if data[:7] != b"\x7fELF\x01\x01\x01":
        raise ValueError("expected little-endian ELF32")
    hdr = struct.unpack_from("<HHIIIIIHHHHHH", data, 16)
    if hdr[1] != 40:
        raise ValueError("expected EM_ARM")
    shoff, shentsize, shnum = hdr[5], hdr[10], hdr[11]
    if shentsize < 40 or not shnum or shoff + shentsize * shnum > len(data):
        raise ValueError("missing or invalid ELF section table")
    sections = [struct.unpack_from("<10I", data, shoff + i * shentsize)
                for i in range(shnum)]
    functions = {}
    mappings = {}
    for section in sections:
        if section[1] not in (2, 11):  # SYMTAB, DYNSYM
            continue
        _, _, _, _, off, size, link, _, _, entsize = section
        if link >= len(sections) or entsize < 16 or off + size > len(data):
            raise ValueError("invalid ELF symbol table")
        strings = sections[link]
        names = data[strings[4]:strings[4] + strings[5]]
        for at in range(off, off + size, entsize):
            nameoff, value, length, info, _, shndx = struct.unpack_from("<IIIBBH", data, at)
            if not (0 < shndx < len(sections)):
                continue
            target = sections[shndx]
            if not target[2] & 4:  # SHF_EXECINSTR
                continue
            end = names.find(b"\0", nameoff)
            if end < 0:
                raise ValueError("unterminated ELF symbol name")
            name = names[nameoff:end].decode("utf-8", "replace")
            address = value & ~1
            if name in ("$a", "$t", "$d") or name.startswith(("$a.", "$t.", "$d.")):
                mappings.setdefault(shndx, {})[address] = name[1]
            if info & 15 == 2:  # STT_FUNC
                key = (shndx, address)
                old = functions.get(key)
                item = (name, length, bool(value & 1))
                if old is None or length > old[1]:
                    functions[key] = item
    if not functions:
        raise ValueError("ELF has no function symbols; cannot establish code coverage")

    engines = {}
    for mode in (cs.CS_MODE_ARM, cs.CS_MODE_THUMB):
        engine = cs.Cs(cs.CS_ARCH_ARM, mode | cs.CS_MODE_LITTLE_ENDIAN)
        engine.detail = True
        engines[mode] = engine
    by_section = {}
    for section_index, address in functions:
        by_section.setdefault(section_index, []).append(address)
    for starts in by_section.values():
        starts.sort()

    findings = []
    gaps = []
    instructions = 0
    decoded_functions = 0
    for (section_index, start), (name, length, thumb) in sorted(functions.items()):
        section = sections[section_index]
        section_start, section_off, section_size = section[3:6]
        section_end = section_start + section_size
        if length:
            end = start + length
        else:
            starts = by_section[section_index]
            next_index = bisect.bisect_right(starts, start)
            end = starts[next_index] if next_index < len(starts) else section_end
        if start < section_start or end > section_end or end <= start:
            raise ValueError(f"invalid function extent: {name}")
        events = sorted(mappings.get(section_index, {}).items())
        event_addresses = [a for a, _ in events]
        cuts = [start] + [a for a, _ in events if start < a < end] + [end]
        seen = False
        for lo, hi in zip(cuts, cuts[1:]):
            mapping_index = bisect.bisect_right(event_addresses, lo) - 1
            mode_name = events[mapping_index][1] if mapping_index >= 0 else ("t" if thumb else "a")
            if mode_name == "d":
                continue
            engine = engines[cs.CS_MODE_THUMB if mode_name == "t" else cs.CS_MODE_ARM]
            offset = section_off + lo - section_start
            if offset < 0 or offset + hi - lo > len(data):
                raise ValueError(f"function outside ELF data: {name}")
            consumed = lo
            for insn in engine.disasm(data[offset:offset + hi - lo], lo):
                seen = True
                consumed = insn.address + insn.size
                instructions += 1
                reasons = []
                if HIGH_FP.search(insn.op_str):
                    reasons.append("D16-D31 or Q register")
                neon_group = getattr(arm_const, "ARM_GRP_NEON", None)
                if neon_group is not None and neon_group in insn.groups:
                    reasons.append("NEON instruction")
                if reasons:
                    findings.append({"address": hex(insn.address), "function": name,
                                     "instruction": f"{insn.mnemonic} {insn.op_str}",
                                     "reasons": reasons})
            if consumed != hi:
                gaps.append({"function": name, "address": hex(consumed),
                             "undecoded_bytes": hi - consumed})
        decoded_functions += seen
    return {"elf": str(path), "functions": decoded_functions,
            "instructions": instructions, "violations": findings,
            "decode_gaps": gaps,
            "passed": bool(instructions) and not findings and not gaps}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    try:
        report = inspect(args.elf)
    except (ValueError, struct.error, OSError) as error:
        parser.exit(2, f"FP check error: {error}\n")
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"{'PASS' if report['passed'] else 'FAIL'}: "
              f"{report['instructions']} instructions, {report['functions']} functions, "
              f"{len(report['violations'])} FP violations, "
              f"{len(report['decode_gaps'])} decode gaps")
        for item in report["violations"][:20]:
            print(f"  {item['address']} {item['function']}: {item['instruction']}")
        for gap in report["decode_gaps"][:10]:
            print(f"  undecoded {gap['address']} {gap['function']}: {gap['undecoded_bytes']} bytes")
    raise SystemExit(0 if report["passed"] else 1)


if __name__ == "__main__":
    main()
