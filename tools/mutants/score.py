#!/usr/bin/env python3
"""Compares one crate's measured cargo-mutants score against the ratchet
floor (HM-119 A3): caught/(caught+missed+timeout) * 100, floors from the
ratchet file. A score below the floor fails the run (exit 1)."""
import sys, pathlib

def score(outcomes: pathlib.Path) -> int:
    caught = missed = 0
    for line in outcomes.joinpath("outcomes.txt").read_text().splitlines():
        parts = line.split()
        if len(parts) < 2:
            continue
        fate = parts[0].strip()
        if fate == "Caught":
            caught += 1
        elif fate in ("Missed", "Timeout"):
            missed += 1
    total = caught + missed
    return round(caught * 100 / total) if total else 0

def main() -> int:
    out_dir, crate, ratchet = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    measured = score(pathlib.Path(out_dir))
    floor = 0
    in_floors = False
    for line in ratchet.read_text().splitlines():
        if line.strip() == "[floors]":
            in_floors = True
            continue
        if line.startswith("["):
            in_floors = False
        if in_floors and line.strip().startswith(f"{crate} ="):
            floor = int(line.split("=")[1].strip())
    print(f"{crate}: mutation score {measured} (floor {floor})")
    return 1 if measured < floor else 0

if __name__ == "__main__":
    sys.exit(main())
