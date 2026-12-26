#!/usr/bin/python3 -I
# An `ssh` whose `-W` leads to a PostgreSQL that asks for nothing: it speaks on stdin and stdout.
# For the tests of `yard query` with the real binary (tests/query.rs). A statement with "big" in it
# is answered with far more than a pipe holds.
import struct
import sys

if "-V" in sys.argv:
    sys.stderr.write("OpenSSH_9.9p1\n")
    sys.exit(0)
if "-W" not in sys.argv:
    sys.exit(0)

read, write = sys.stdin.buffer, sys.stdout.buffer


def take(length):
    data = read.read(length)
    if len(data) < length:
        sys.exit(0)
    return data


def say(tag, body):
    write.write(tag + struct.pack(">I", len(body) + 4) + body)


take(struct.unpack(">I", take(4))[0] - 4)
say(b"R", struct.pack(">I", 0))
say(b"Z", b"I")
write.flush()
statement = b""
while True:
    tag = take(1)
    body = take(struct.unpack(">I", take(4))[0] - 4)
    if tag == b"Q":
        if body.startswith(b"ROLLBACK"):
            continue
        say(b"C", b"OK\0")
        say(b"Z", b"T")
    elif tag == b"P":
        statement = body
    elif tag == b"S":
        say(b"1", b"")
        say(b"2", b"")
        say(b"T", struct.pack(">H", 1) + b"v\0" + bytes(18))
        value = b"x" * 1500
        for _ in range(400 if b"big" in statement else 1):
            say(b"D", struct.pack(">HI", 1, len(value)) + value)
        say(b"C", b"SELECT\0")
        say(b"Z", b"T")
    elif tag == b"X":
        sys.exit(0)
    write.flush()
