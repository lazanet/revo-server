#!/usr/bin/env python3
"""Compare this server's replies against the recorded session's, field by field.

Both inputs are the output of `decode-capture`. The comparison is per command
and on field *names* only: what a recorded session answers with that this one does
not, and what this one invents that no recorded session carries.

This found two real faults in one pass after several sessions of reasoning
about the protocol had found neither: a disconnect answered with a server list
the recorded session never carries, and an announcement list with no entries where the
recorded session has three. Field names are cheap to compare and the client cares
about every one of them.

Usage:
    decode-capture theirs.jsonl > theirs.txt
    decode-capture ours.jsonl   > ours.txt
    diff-replies.py theirs.txt ours.txt
"""
import re
import sys


def replies(path):
    """Map each command to the union of field names its replies carried."""
    out = {}
    for line in open(path):
        if "result=" not in line:
            continue
        command = re.search(r'msgid="([A-Z_]+)"', line)
        if not command:
            continue
        fields = set(re.findall(r"(?:^|,)([a-z_0-9]+)=", line))
        out.setdefault(command.group(1), set()).update(fields)
    return out


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    theirs, ours = replies(sys.argv[1]), replies(sys.argv[2])

    for command in sorted(theirs):
        if command not in ours:
            continue
        missing = sorted(theirs[command] - ours[command])
        invented = sorted(ours[command] - theirs[command])
        if missing or invented:
            print(command)
            if missing:
                print(f"    they send, we do not: {', '.join(missing)}")
            if invented:
                print(f"    we send, they do not: {', '.join(invented)}")

    unanswered = sorted(set(theirs) - set(ours))
    if unanswered:
        print(f"\nnever reached in our session: {', '.join(unanswered)}")


if __name__ == "__main__":
    main()
