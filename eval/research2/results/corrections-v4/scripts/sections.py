#!/usr/bin/env python3
"""sha256 of every section of cube files (format: magic 6, version u32, header len u64, header,
n u32, n x (tag 4, offset u64, len u64, checksum u64, pad u32), data, checksum)."""
import hashlib, struct, sys
for p in sys.argv[1:]:
    b = open(p, "rb").read()
    ver = struct.unpack_from("<I", b, 6)[0]
    hl = struct.unpack_from("<Q", b, 10)[0]
    pos = 18 + hl
    n = struct.unpack_from("<I", b, pos)[0]; pos += 4
    out = []
    for i in range(n):
        tag = b[pos:pos + 4].decode(); off, ln = struct.unpack_from("<QQ", b, pos + 4); pos += 32
        out.append(f"{tag}:{ln}:{hashlib.sha256(b[off:off + ln]).hexdigest()[:16]}")
    print(p.split("/")[-1], f"v{ver}", " ".join(out))
