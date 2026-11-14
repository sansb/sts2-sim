"""The sts-sim Rust engine in this process, through its C ABI.

The engine's handle ABI (`engine/wasm/src/lib.rs`, the exports the site's wasm
module has) builds as a native cdylib unchanged:

    cd sim/v0.111.0/engine/wasm && cargo build --release --locked

which leaves `target/release/libsts_sim_wasm.dylib` (`.so` on Linux,
`sts_sim_wasm.dll` on Windows); `STS_ENGINE_LIB` names another file. Two ABI
rules shape this module, as they shape the Autopilot mod's NativeEngine: the
engine keeps its states in a Rust `thread_local!`, so every call must come from
one thread (the harness drives everything from Python's main thread); and a
request buffer must come from `sts_alloc`, which the call that takes it frees.
A response is valid until the next call, so it is copied out at once.
"""
import ctypes
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CRATE = HERE.parents[1] / "engine" / "wasm"
BUILD = "v0.111.0"

_NAMES = {"darwin": "libsts_sim_wasm.dylib", "win32": "sts_sim_wasm.dll"}


def library_path():
    if os.environ.get("STS_ENGINE_LIB"):
        return Path(os.environ["STS_ENGINE_LIB"])
    return CRATE / "target" / "release" / _NAMES.get(sys.platform, "libsts_sim_wasm.so")


class EngineError(RuntimeError):
    pass


class Engine:
    """One loaded engine. Every method returns the engine's JSON response
    parsed; a state is an integer handle the engine keeps until `drop`."""

    def __init__(self, path=None):
        path = Path(path or library_path())
        if not path.exists():
            raise EngineError(f"no engine library at {path}: build it with "
                              f"`cargo build --release --locked` in {CRATE}")
        lib = self.lib = ctypes.CDLL(str(path))
        u32, ptr = ctypes.c_uint32, ctypes.c_void_p
        for name, args in (("sts_alloc", [u32]), ("sts_out_ptr", []), ("sts_api_version", []),
                           ("sts_entry", [ptr, u32]), ("sts_load", [ptr, u32]),
                           ("sts_legal", [u32]), ("sts_apply", [u32, ptr, u32]),
                           ("sts_selected_uids", [u32, ptr, u32]), ("sts_project", [u32]),
                           ("sts_project_text", [u32]), ("sts_drop", [u32]),
                           ("sts_search", [ptr, u32])):
            fn = getattr(lib, name)
            fn.argtypes = args
            fn.restype = ptr if name in ("sts_alloc", "sts_out_ptr") else u32

    def _out(self, n):
        return b"" if n == 0 else ctypes.string_at(self.lib.sts_out_ptr(), n)

    def _request(self, text, fn, *head):
        data = (text if isinstance(text, str) else json.dumps(text)).encode()
        buf = self.lib.sts_alloc(len(data))
        ctypes.memmove(buf, data, len(data))
        return self._out(fn(*head, buf, len(data)))

    @staticmethod
    def _json(raw):
        return json.loads(raw) if raw else None

    def api_version(self):
        return int(self.lib.sts_api_version())

    def entry(self, request):
        """`sts-sim entry` on a save: a canonical v2 document, or an object
        naming the refusal. Returned as text, which `load` takes."""
        return self._request(request, self.lib.sts_entry).decode()

    def load(self, document):
        return self._json(self._request(document, self.lib.sts_load))

    def legal(self, sid):
        return self._json(self._out(self.lib.sts_legal(sid)))

    def apply(self, sid, action):
        return self._json(self._request(action, self.lib.sts_apply, sid))

    def selected_uids(self, sid, action):
        return self._json(self._request(action, self.lib.sts_selected_uids, sid))

    def project(self, sid):
        return self._json(self._out(self.lib.sts_project(sid)))

    def project_text(self, sid):
        return self._out(self.lib.sts_project_text(sid)).decode()

    def drop(self, sid):
        return self._json(self._out(self.lib.sts_drop(sid)))

    def search(self, request):
        return self._json(self._request(request, self.lib.sts_search))
