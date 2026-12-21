#!/usr/bin/env python3
"""Empties the page cache of some files without root (run.py's *-cold scenarios): takes memory, in
incompressible pages, until none of the files is cached any more (mincore) or the cap is reached, then
exits and gives it all back. The system drops cached files before anything else, so what was read from
them before is read from the disk again, as after a restart.

    python3 tools/perf/launch/evict.py <cap GiB> <file> ...    prints {"taken_gib": .., "cached_pct": {file: %}}
"""
import ctypes, json, mmap, os, sys


def resident(path):
    """The share of a file in the page cache, in %."""
    n = os.path.getsize(path)
    if not n: return 0.0
    libc = ctypes.CDLL(None)
    libc.mmap.restype = ctypes.c_void_p
    libc.mmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_longlong]
    libc.munmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    fd = os.open(path, os.O_RDONLY)
    try:
        p = libc.mmap(None, n, mmap.PROT_READ, mmap.MAP_SHARED, fd, 0)
        pages = -(-n // mmap.PAGESIZE)
        vec = (ctypes.c_char * pages)()
        libc.mincore(ctypes.c_void_p(p), ctypes.c_size_t(n), vec)
        libc.munmap(p, n)
    finally:
        os.close(fd)
    return round(100 * sum(b & 1 for b in vec.raw) / pages, 1)


if __name__ == '__main__':
    cap, files = float(sys.argv[1]), sys.argv[2:]
    # Pages written and not yet on the disk can't be dropped: a binary just copied here stayed a third
    # cached under any amount of pressure until they were.
    os.sync()
    held, step = [], 256  # MiB at a time; one random MiB repeated, so every 16 KB page differs from the compressor's view
    while len(held) * step < cap * 1024 and any(resident(f) > 0 for f in files):
        for _ in range(8): held.append(bytearray(os.urandom(1 << 20)) * step)
    print(json.dumps(dict(taken_gib=round(len(held) * step / 1024, 1), cached_pct={os.path.basename(f): resident(f) for f in files})))
