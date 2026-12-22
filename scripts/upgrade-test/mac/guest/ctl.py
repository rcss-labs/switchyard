#!/usr/bin/env python3
"""ctl.py SESSION_ID TEXT | ctl.py '*' go: types a line into the terminal of a session in client.py, or opens the held terminals."""
import os, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(os.path.expanduser("~/client.sock"))
s.sendall((sys.argv[1] + " " + sys.argv[2] + "\n").encode())
