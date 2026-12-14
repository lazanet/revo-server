#!/usr/bin/env python3
"""Extract PES 2013's command/error table from the client.

This generation has no generated codecs - nothing in it is named
`commandautomake` - so the neat per-command vocabulary blocks that
`pes2017-command-schema.py` reads do not exist here. What does exist is a table
pairing each command with every error token the client has a name for, emitted
as consecutive strings:

    CMD_LOGIN, ERR_NOTGETCCODE, CMD_LOGIN, ERR_PARAMCHECK_FAILED,
    CMD_LOGIN, ERR_INVALID_ACCOUNT, CMD_LOGIN, ERR_DIFFERENT_PATCHVERSION

That is worth having on its own. A refusal this server invents, or spells
differently, is one the client has no branch for, and this says exactly which
tokens each command understands.

    pes2013-command-errors.py <exe> [command-substring]
"""
import collections
import re
import sys


def strings(data):
    """Every printable NUL-terminated string, with its offset."""
    for match in re.finditer(rb"[\x20-\x7e]{3,}\x00", data):
        yield match.start(), match.group()[:-1].decode("ascii")


def main():
    data = open(sys.argv[1], "rb").read()
    wanted = sys.argv[2] if len(sys.argv) > 2 else ""

    pairs = collections.defaultdict(set)
    previous = None
    for _, text in strings(data):
        if previous and previous.startswith("CMD_") and text.startswith("ERR"):
            pairs[previous].add(text)
        previous = text

    for command in sorted(pairs):
        if wanted and wanted not in command:
            continue
        print(f"{command}")
        print(f"    refuses with: {', '.join(sorted(pairs[command]))}")
    print(f"\n{len(pairs)} commands with named errors", file=sys.stderr)


if __name__ == "__main__":
    main()
