"""Print the SHA-256 fingerprint of the TLS certificate of an RDP server on 127.0.0.1."""

import hashlib
import socket
import ssl
import struct
import sys

PROTOCOL_SSL, PROTOCOL_HYBRID, PROTOCOL_HYBRID_EX = 1, 2, 8

# TPKT header, X.224 Connection Request, RDP_NEG_REQ asking for TLS or NLA.
negotiation = struct.pack("<BBHI", 1, 0, 8, PROTOCOL_SSL | PROTOCOL_HYBRID)
x224 = bytes([6 + len(negotiation), 0xE0, 0, 0, 0, 0, 0]) + negotiation
request = struct.pack(">BBH", 3, 0, 4 + len(x224)) + x224

context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
context.check_hostname = False
context.verify_mode = ssl.CERT_NONE

with socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=10) as raw:
    raw.sendall(request)
    answer = raw.recv(64)
    # Byte 11 is 2 for RDP_NEG_RSP, 3 for a refusal.
    if len(answer) < 19 or answer[11] != 2:
        sys.exit("no TLS offered")
    selected = struct.unpack("<I", answer[15:19])[0]
    with context.wrap_socket(raw) as tls:
        digest = hashlib.sha256(tls.getpeercert(binary_form=True)).hexdigest()

nla = selected in (PROTOCOL_HYBRID, PROTOCOL_HYBRID_EX)
print(f"sha256:{digest} {'NLA' if nla else 'TLS'}")
