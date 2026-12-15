"""Lightweight BLAKE3 hash verifier (C `blake3` package if present, pure-Python fallback).

Used by `mcp_server.py` (`download_version_package`) to verify downloaded file/ZIP64
integrity against the server's BLAKE3 digest with zero mandatory third-party dependencies.
"""

from __future__ import annotations

import os
import struct
from typing import List, Optional, Tuple

try:
    import blake3 as _blake3_ext  # type: ignore

    HAS_BLAKE3_EXT = True
except ImportError:
    _blake3_ext = None
    HAS_BLAKE3_EXT = False

_IV = (
    0x6A09E667,
    0xBB67AE85,
    0x3C6EF372,
    0xA54FF53A,
    0x510E527F,
    0x9B05688C,
    0x1F83D9AB,
    0x5BE0CD19,
)
_MSG_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_CHUNK_START = 1 << 0
_CHUNK_END = 1 << 1
_PARENT = 1 << 2
_ROOT = 1 << 3
_BLOCK_LEN = 64
_CHUNK_LEN = 1024
_MASK32 = 0xFFFFFFFF

# Cap pure-Python BLAKE3 hashing at 16 MiB so multi-hundred-MB downloads do not stall
# when the native C `blake3` extension is unavailable.
PURE_PY_MAX_BYTES = 16 * 1024 * 1024


def _rotr32(x: int, n: int) -> int:
    return ((x >> n) | (x << (32 - n))) & _MASK32


def _g(s: List[int], a: int, b: int, c: int, d: int, mx: int, my: int) -> None:
    s[a] = (s[a] + s[b] + mx) & _MASK32
    s[d] = _rotr32(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & _MASK32
    s[b] = _rotr32(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + my) & _MASK32
    s[d] = _rotr32(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & _MASK32
    s[b] = _rotr32(s[b] ^ s[c], 7)


def _compress(
    cv: List[int],
    block_words: List[int],
    counter: int,
    block_len: int,
    flags: int,
) -> List[int]:
    s = [
        cv[0], cv[1], cv[2], cv[3],
        cv[4], cv[5], cv[6], cv[7],
        _IV[0], _IV[1], _IV[2], _IV[3],
        counter & _MASK32,
        (counter >> 32) & _MASK32,
        block_len,
        flags,
    ]
    m = list(block_words)
    for rnd in range(7):
        _g(s, 0, 4, 8, 12, m[0], m[1])
        _g(s, 1, 5, 9, 13, m[2], m[3])
        _g(s, 2, 6, 10, 14, m[4], m[5])
        _g(s, 3, 7, 11, 15, m[6], m[7])
        _g(s, 0, 5, 10, 15, m[8], m[9])
        _g(s, 1, 6, 11, 12, m[10], m[11])
        _g(s, 2, 7, 8, 13, m[12], m[13])
        _g(s, 3, 4, 9, 14, m[14], m[15])
        if rnd < 6:
            m = [m[i] for i in _MSG_PERM]
    for i in range(8):
        s[i] ^= s[i + 8]
        s[i + 8] ^= cv[i]
    return s


def _words_from_le_bytes(data: bytes) -> List[int]:
    if len(data) < _BLOCK_LEN:
        data = data + b"\x00" * (_BLOCK_LEN - len(data))
    return list(struct.unpack("<16I", data[:_BLOCK_LEN]))


class _PureBlake3Hasher:
    """Reference-accurate pure-Python streaming BLAKE3 (32-byte digest)."""

    def __init__(self) -> None:
        self._cv_stack: List[List[int]] = []
        self._chunk_cv: List[int] = list(_IV)
        self._chunk_counter: int = 0
        self._block_buf = bytearray()
        self._blocks_compressed: int = 0

    def _chunk_len(self) -> int:
        return self._blocks_compressed * _BLOCK_LEN + len(self._block_buf)

    def _chunk_output(self) -> Tuple[List[int], List[int], int, int, int]:
        flags = _CHUNK_END
        if self._blocks_compressed == 0:
            flags |= _CHUNK_START
        return (
            self._chunk_cv,
            _words_from_le_bytes(bytes(self._block_buf)),
            self._chunk_counter,
            len(self._block_buf),
            flags,
        )

    @staticmethod
    def _parent_output(left_cv: List[int], right_cv: List[int]) -> Tuple[List[int], List[int], int, int, int]:
        return (list(_IV), left_cv + right_cv, 0, _BLOCK_LEN, _PARENT)

    def _add_chunk_cv(self, new_cv: List[int], total_chunks: int) -> None:
        while total_chunks & 1 == 0:
            left = self._cv_stack.pop()
            out = self._parent_output(left, new_cv)
            new_cv = _compress(*out)[:8]
            total_chunks >>= 1
        self._cv_stack.append(new_cv)

    def update(self, data: bytes | memoryview) -> None:
        mv = memoryview(data)
        pos = 0
        n = len(mv)
        while pos < n:
            if self._chunk_len() == _CHUNK_LEN:
                out = self._chunk_output()
                cv = _compress(*out)[:8]
                total_chunks = self._chunk_counter + 1
                self._add_chunk_cv(cv, total_chunks)
                self._chunk_cv = list(_IV)
                self._chunk_counter = total_chunks
                self._block_buf.clear()
                self._blocks_compressed = 0

            take = min(_CHUNK_LEN - self._chunk_len(), n - pos)
            end = pos + take
            while pos < end:
                if len(self._block_buf) == _BLOCK_LEN:
                    flags = _CHUNK_START if self._blocks_compressed == 0 else 0
                    self._chunk_cv = _compress(
                        self._chunk_cv,
                        _words_from_le_bytes(bytes(self._block_buf)),
                        self._chunk_counter,
                        _BLOCK_LEN,
                        flags,
                    )[:8]
                    self._blocks_compressed += 1
                    self._block_buf.clear()
                want = min(_BLOCK_LEN - len(self._block_buf), end - pos)
                self._block_buf.extend(mv[pos : pos + want])
                pos += want

    def hexdigest(self) -> str:
        out = self._chunk_output()
        remaining = len(self._cv_stack)
        while remaining > 0:
            remaining -= 1
            right_cv = _compress(*out)[:8]
            out = self._parent_output(self._cv_stack[remaining], right_cv)
        cv, bw, ctr, blen, flags = out
        root_words = _compress(cv, bw, ctr, blen, flags | _ROOT)[:8]
        return struct.pack("<8I", *root_words).hex()


def blake3_hex_bytes(data: bytes) -> str:
    """Compute BLAKE3 hex digest of `data`."""
    if HAS_BLAKE3_EXT and _blake3_ext is not None:
        return _blake3_ext.blake3(data).hexdigest()
    h = _PureBlake3Hasher()
    h.update(data)
    return h.hexdigest()


def blake3_hex_file(
    path: str | os.PathLike[str],
    max_pure_py_bytes: int = PURE_PY_MAX_BYTES,
) -> Tuple[Optional[str], str]:
    """Compute BLAKE3 hex digest of a file on disk.

    Returns `(hex_digest_or_none, method)` where `method` is:
    - `"blake3"` (native C extension)
    - `"blake3_pure_py"` (pure-Python stdlib implementation)
    - `"skipped_size_limit"` (file exceeded `max_pure_py_bytes` without C extension)
    """
    file_size = os.path.getsize(path)
    if HAS_BLAKE3_EXT and _blake3_ext is not None:
        h = _blake3_ext.blake3()
        with open(path, "rb") as f:
            while True:
                chunk = f.read(262144)
                if not chunk:
                    break
                h.update(chunk)
        return h.hexdigest(), "blake3"

    if file_size > max_pure_py_bytes:
        return None, "skipped_size_limit"

    ph = _PureBlake3Hasher()
    with open(path, "rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            ph.update(chunk)
    return ph.hexdigest(), "blake3_pure_py"
