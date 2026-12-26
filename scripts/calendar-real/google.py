#!/usr/bin/env python3
"""A stand-in of Google's sign-in and Calendar API for scripts/calendar-real.sh.

Python's standard library only, on 127.0.0.1. The person, calendars and events are invented and
placed relative to the time it starts. It takes the client secret from STANDIN_CLIENT_SECRET and
writes every request to --log, without a code, token, secret, state or challenge.

Under /api/ it answers as a Yumdrake that refuses every token: that is how the script makes Core
send a notice. Under /control/ the script changes what happens next.
"""
import argparse
import base64
import datetime
import hashlib
import json
import os
import re
import secrets
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SCOPES = (
    "https://www.googleapis.com/auth/calendar.events.readonly",
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
)
ACCOUNT = "dana@example.com"
TEAM = "team@group.calendar.google.com"
HOLIDAYS = "holidays@group.v.calendar.google.com"
# What of a query is written to the log.
LOGGED = ("fields", "timeMin", "timeMax", "singleEvents", "orderBy", "maxResults", "pageToken",
          "response_type", "code_challenge_method", "prompt", "scope")


def now():
    return datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)


def stamp(moment):
    return moment.isoformat().replace("+00:00", "Z")


class Google:
    def __init__(self, options):
        self.client_id = options.client_id
        self.client_secret = os.environ.get("STANDIN_CLIENT_SECRET", "")
        self.sign_in = options.sign_in
        self.page_size = options.page_size
        self.access_seconds = options.access_seconds
        self.log_path = options.log
        self.lock = threading.Lock()
        self.codes = {}
        self.refresh_tokens = {}  # token -> granted scopes
        self.access_tokens = {}  # token -> when it ends
        self.started = now()
        # "Free for 48 minutes": Core counts a started minute, and a sign-in takes some seconds.
        self.meeting = (self.started + datetime.timedelta(minutes=47, seconds=50), 30)

    def events(self, calendar):
        def at(minutes):
            return stamp(self.started + datetime.timedelta(minutes=minutes))

        def timed(uid, title, start, end, **more):
            event = {
                "id": uid, "iCalUID": uid + "@example.com", "status": "confirmed",
                "eventType": "default", "summary": title,
                "htmlLink": "https://www.google.com/calendar/event?eid=" + uid,
                "description": "Notes of " + title, "location": "Room " + title,
                "start": {"dateTime": start}, "end": {"dateTime": end},
                "attendees": [{"email": ACCOUNT, "self": True, "responseStatus": "accepted"},
                              {"email": "kim@example.com", "responseStatus": "accepted"}],
            }
            event.update(more)
            return event

        if calendar == ACCOUNT:
            start, minutes = self.meeting
            today = self.started.date()
            declined = [{"email": ACCOUNT, "self": True, "responseStatus": "declined"},
                        {"email": "kim@example.com", "responseStatus": "accepted"}]
            # Besides the meeting: three that run now and must hold nothing.
            return [
                {"id": "allday", "iCalUID": "allday@example.com", "status": "confirmed",
                 "summary": "Offsite", "start": {"date": today.isoformat()},
                 "end": {"date": (today + datetime.timedelta(days=2)).isoformat()}},
                timed("declined", "Declined chat", at(-5), at(180), attendees=declined),
                timed("free", "Reading time", at(-4), at(180), transparency="transparent"),
                timed("sprint", "Sprint review", stamp(start),
                      stamp(start + datetime.timedelta(minutes=minutes)),
                      hangoutLink="https://meet.google.com/abc-defg-hij"),
            ]
        # These calendars are off: a Core that asked them would be held by this one.
        if calendar == TEAM:
            return [timed("team", "Team standup", at(-5), at(60))]
        if calendar == HOLIDAYS:
            return []
        return None

    def calendars(self):
        return [
            {"id": ACCOUNT, "summary": "Dana", "primary": True},
            {"id": TEAM, "summary": "Team"},
            {"id": HOLIDAYS, "summary": "Holidays"},
        ]


def instant(point):
    text = point.get("dateTime") or point["date"] + "T00:00:00Z"
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))


def parse_mask(text):
    """Google's `fields`: names with `a/b` and `a(b,c)`. {} under a name means all of it."""
    tokens = re.findall(r"[A-Za-z]+|[(),/]", text)
    if "".join(tokens) != text:
        raise ValueError(text)

    def one(tree):
        name = tokens.pop(0)
        if not name.isalpha():
            raise ValueError(text)
        node = tree.setdefault(name, {})
        if tokens and tokens[0] == "/":
            tokens.pop(0)
            one(node)
        elif tokens and tokens[0] == "(":
            tokens.pop(0)
            several(node)
            if not tokens or tokens.pop(0) != ")":
                raise ValueError(text)

    def several(tree):
        if not tokens:
            raise ValueError(text)
        one(tree)
        while tokens and tokens[0] == ",":
            tokens.pop(0)
            one(tree)

    tree = {}
    several(tree)
    if tokens:
        raise ValueError(text)
    return tree


def masked(value, tree):
    """Only what the mask names."""
    if not tree:
        return value
    if isinstance(value, list):
        return [masked(item, tree) for item in value]
    if not isinstance(value, dict):
        return value
    return {k: masked(v, tree[k]) for k, v in value.items() if k in tree}


def answer_page(items, query, size):
    """A page of `items`, or what of it `fields` asks for. Core has to ask with a mask."""
    try:
        tree = parse_mask(query["fields"])
    except (KeyError, ValueError):
        return refusal(400, "a fields mask that can be read is needed", "invalid")
    return 200, masked(page(items, query, size), tree)


def page(items, query, size):
    size = min(size, int(query.get("maxResults") or size))
    first = int(query.get("pageToken") or 0)
    answer = {"items": items[first:first + size]}
    if first + size < len(items):
        answer["nextPageToken"] = str(first + size)
    return answer


def refusal(status, message, reason):
    return status, {"error": {"code": status, "message": message,
                              "errors": [{"reason": reason, "message": message}]}}


class Handler(BaseHTTPRequestHandler):
    server_version = "standin"
    timeout = 30

    def log_message(self, *args):
        pass

    def do_GET(self):
        self.serve("GET")

    def do_POST(self):
        self.serve("POST")

    def serve(self, method):
        google = self.server.google
        url = urllib.parse.urlsplit(self.path)
        query = dict(urllib.parse.parse_qsl(url.query))
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length).decode() if 0 < length <= 65536 else ""
        note = {}
        location = None
        with google.lock:
            if url.path == "/o/oauth2/v2/auth" and method == "GET":
                status, answer, location = self.authorize(google, query)
            elif url.path == "/token" and method == "POST":
                form = dict(urllib.parse.parse_qsl(body))
                note["grant_type"] = form.get("grant_type")
                status, answer = self.token(google, form)
                note["error"] = answer.get("error")
            elif url.path.startswith("/calendar/v3/") and method == "GET":
                status, answer = self.calendar(google, url.path, query)
            elif url.path.startswith("/api/"):
                status, answer = 401, {"error": {"message": "the token is not known"}}
            elif url.path.startswith("/control/") and method == "POST":
                status, answer = self.control(google, url.path, body)
            else:
                status, answer = refusal(404, "Not Found", "notFound")
            with open(google.log_path, "a", encoding="utf-8") as log:
                line = {"method": method, "path": url.path, "status": status,
                        "query": {k: v for k, v in query.items() if k in LOGGED}}
                line.update({k: v for k, v in note.items() if v})
                log.write(json.dumps(line) + "\n")
        data = json.dumps(answer).encode()
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def authorize(self, google, query):
        redirect = urllib.parse.urlsplit(query.get("redirect_uri", ""))
        problem = None
        if query.get("client_id") != google.client_id:
            problem = "unknown client_id"
        elif redirect.scheme != "http" or redirect.hostname not in ("127.0.0.1", "localhost"):
            problem = "redirect_uri is not on this computer"
        elif query.get("response_type") != "code" or query.get("prompt") != "consent":
            problem = "response_type=code and prompt=consent are needed"
        elif query.get("code_challenge_method") != "S256" or not query.get("code_challenge"):
            problem = "PKCE with S256 is needed"
        elif not query.get("state"):
            problem = "state is needed"
        elif sorted(query.get("scope", "").split()) != sorted(SCOPES):
            problem = "the two read-only scopes and no other are needed"
        if problem:
            return 400, {"error": "invalid_request", "error_description": problem}, None
        back = {"state": query["state"]}
        if google.sign_in == "denied":
            back["error"] = "access_denied"
        else:
            code = "STANDIN-CODE-" + secrets.token_urlsafe(24)
            granted = SCOPES[:1] if google.sign_in == "one-scope" else SCOPES
            google.codes[code] = (query["code_challenge"], query["redirect_uri"], granted)
            back["code"] = code
        return 302, {}, query["redirect_uri"] + "?" + urllib.parse.urlencode(back)

    def token(self, google, form):
        if (form.get("client_id") != google.client_id
                or form.get("client_secret", "") != google.client_secret):
            return 401, {"error": "invalid_client"}
        answer = {"token_type": "Bearer", "expires_in": google.access_seconds}
        if form.get("grant_type") == "authorization_code":
            # A code works once, also when the rest of the request is wrong.
            known = google.codes.pop(form.get("code"), None)
            if not known:
                return 400, {"error": "invalid_grant"}
            challenge, redirect, granted = known
            digest = hashlib.sha256(form.get("code_verifier", "").encode()).digest()
            if (base64.urlsafe_b64encode(digest).rstrip(b"=").decode() != challenge
                    or form.get("redirect_uri") != redirect):
                return 400, {"error": "invalid_grant"}
            refresh = "STANDIN-RT-" + secrets.token_urlsafe(24)
            google.refresh_tokens[refresh] = granted
            answer["refresh_token"] = refresh
        elif form.get("grant_type") == "refresh_token":
            granted = google.refresh_tokens.get(form.get("refresh_token"))
            if not granted:
                return 400, {"error": "invalid_grant"}
        else:
            return 400, {"error": "unsupported_grant_type"}
        access = "STANDIN-AT-" + secrets.token_urlsafe(24)
        google.access_tokens[access] = now() + datetime.timedelta(seconds=google.access_seconds)
        answer.update(access_token=access, scope=" ".join(granted))
        return 200, answer

    def calendar(self, google, path, query):
        kind, _, token = self.headers.get("Authorization", "").partition(" ")
        ends = google.access_tokens.get(token)
        if kind != "Bearer" or not ends or ends <= now():
            return refusal(401, "Invalid Credentials", "authError")
        if path == "/calendar/v3/users/me/calendarList":
            return answer_page(google.calendars(), query, google.page_size)
        parts = path.split("/")
        if len(parts) != 6 or parts[3] != "calendars" or parts[5] != "events":
            return refusal(404, "Not Found", "notFound")
        events = google.events(urllib.parse.unquote(parts[4]))
        if events is None:
            return refusal(404, "Not Found", "notFound")
        if query.get("singleEvents") != "true" or query.get("orderBy") != "startTime":
            return refusal(400, "singleEvents and orderBy=startTime are needed", "invalid")
        try:
            low = instant({"dateTime": query["timeMin"]})
            high = instant({"dateTime": query["timeMax"]})
        except (KeyError, ValueError):
            return refusal(400, "timeMin and timeMax are needed", "invalid")
        found = [e for e in events if instant(e["end"]) > low and instant(e["start"]) < high]
        found.sort(key=lambda e: instant(e["start"]))
        return answer_page(found, query, google.page_size)

    def control(self, google, path, body):
        asked = json.loads(body or "{}")
        if path == "/control/meeting":
            start = now() + datetime.timedelta(seconds=asked["in_seconds"])
            google.meeting = (start, asked.get("minutes", 30))
        elif path == "/control/sign-in" and asked.get("mode") in ("ok", "denied", "one-scope"):
            google.sign_in = asked["mode"]
        elif path == "/control/end-logins":
            google.refresh_tokens.clear()
            google.access_tokens.clear()
        else:
            return 400, {"error": "unknown control"}
        return 200, {}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=0, help="0: a free one")
    parser.add_argument("--port-file", help="where the port is written once it listens")
    parser.add_argument("--log", required=True, help="one JSON line for each request")
    parser.add_argument("--client-id", required=True)
    parser.add_argument("--sign-in", choices=("ok", "denied", "one-scope"), default="ok")
    parser.add_argument("--page-size", type=int, default=2)
    parser.add_argument("--access-seconds", type=int, default=3600,
                        help="how long an access token works")
    options = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", options.port), Handler)
    server.google = Google(options)
    port = server.server_address[1]
    if options.port_file:
        with open(options.port_file + ".new", "w", encoding="utf-8") as out:
            out.write(f"{port}\n")
        os.replace(options.port_file + ".new", options.port_file)
    print(f"google stand-in on http://127.0.0.1:{port}", file=sys.stderr, flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
