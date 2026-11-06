#!/usr/bin/env python3
"""CLI utility to query Hex-Rays / IDA Pro via ida-mcp / ida-domain."""
import sys
import asyncio
from pathlib import Path
from ida_mcp import mcp

def run_query(db_path: str, code: str):
    res = mcp.open_database(path=db_path)
    # print(f"Attached to DB: {db_path} (instance {res.get('instance_id')})", file=sys.stderr)
    return asyncio.run(mcp.execute_python(code))

if __name__ == "__main__":
    if len(sys.argv) < 3:
        print("Usage: idamcp.py <db_path> <python_code_or_file> [args...]")
        sys.exit(1)
    db_path = sys.argv[1]
    arg = sys.argv[2]
    if Path(arg).is_file():
        code = Path(arg).read_text()
    else:
        code = arg
    out = run_query(db_path, code)
    if out is not None:
        print(out)
