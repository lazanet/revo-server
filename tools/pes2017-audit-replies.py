#!/usr/bin/env python3
"""Check this server's replies against what PES 2017 actually reads.

Takes the schema `pes2017-command-schema.py` extracts and a decoded capture of
a session, and reports three things per command:

  * a field sent as a number that the client reads as text, or as a scalar that
    it unpacks as its own document. Neither fails politely: the first faults in
    the C runtime on `strtol(NULL)`, the second in msgpack reading a type byte
    through a null pointer.
  * a field the client reads and this server does not send. Usually harmless -
    those decoders leave an absent key at its default - but worth seeing.
  * a field this server sends that the client has no name for, which is dead
    weight and sometimes a sign the reply was written for another generation.

Every mistake this project made against PES 2017's replies would have shown up
here without running the game once.

    pes2017-audit-replies.py <schema.txt> <decoded-capture.txt>
"""
import re
import sys


def load_schema(path):
    schema = {}
    command = None
    for line in open(path):
        if not line.startswith(" "):
            command = line.strip()
        elif line.strip().startswith("reads:") and command:
            fields = {}
            for item in line.split("reads:", 1)[1].strip().split(", "):
                if not item:
                    continue
                name, _, kind = item.partition(":")
                fields[name] = kind or "plain"
            schema[command] = fields
    return schema


def replies(path):
    """Every server-to-client reply in a decoded capture, by command."""
    out = []
    direction = None
    for line in open(path):
        if line.startswith("[s2c]"):
            direction = "s2c"
            continue
        if line.startswith("[c2s]"):
            direction = "c2s"
            continue
        if direction != "s2c" or "msgid=" not in line:
            continue
        direction = None
        body = line.strip()
        command = re.search(r'msgid="([A-Z_]+)"', body)
        if not command:
            continue
        fields = {}
        for name, value in re.findall(r'([a-z_A-Z0-9\[\]]+)=([^,]+)', body):
            if value.startswith('"'):
                fields[name] = "text"
            elif value.startswith("["):
                fields[name] = "list"
            elif value.startswith("{"):
                fields[name] = "nested"
            else:
                fields[name] = "number"
        out.append((command.group(1), fields))
    return out


def main():
    schema = load_schema(sys.argv[1])
    problems = 0
    for command, sent in replies(sys.argv[2]):
        wanted = schema.get(command)
        if wanted is None:
            print(f"{command}: no schema for this command")
            continue
        wrong, missing, extra = [], [], []
        for field, kind in sent.items():
            want = wanted.get(field)
            if want is None:
                if field not in ("msgid", "rqid", "result"):
                    extra.append(field)
            elif want == "text" and kind != "text":
                wrong.append(f"{field}: sent as {kind}, read as text")
            elif want == "nested" and kind not in ("nested", "list"):
                wrong.append(f"{field}: sent as {kind}, unpacked as a document")
        for field, want in wanted.items():
            if field not in sent and field not in ("msgid", "rqid", "result"):
                missing.append(field)
        if wrong or extra or missing:
            print(f"{command}")
            for line in wrong:
                print(f"    WRONG  {line}")
                problems += 1
            if missing:
                print(f"    absent {', '.join(sorted(missing))}")
            if extra:
                print(f"    unread {', '.join(sorted(extra))}")
    print(f"\n{problems} fields in a shape the client does not read", file=sys.stderr)


if __name__ == "__main__":
    main()
