"""CanBus.recv must ignore the adapter's own error frames. No hardware."""
import os
import sys
import types

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import canload

msg = lambda data, err: types.SimpleNamespace(data=data, is_error_frame=err)
queue = [msg(bytes([0, 12, 0, 0, 0, 0, 0, 0]), True), msg(b"short", False), msg(b"\x10\0\0\0\0\0\0\0", False)]
b = object.__new__(canload.CanBus)
b.bus = types.SimpleNamespace(recv=lambda timeout: queue.pop(0) if queue else None)
assert b.recv(1) == b"\x10\0\0\0\0\0\0\0" and b.recv(0) is None
print("ok adapter warnings are not taken for messages")
