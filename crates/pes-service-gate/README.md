# pes-service-news

The service every title in this family contacts first. Four requests, all
answered from configuration, none touching domain state.

| Request | Reply | Carries |
|---|---|---|
| `0x2005` | `0x2002`, `0x2003`, `0x2004` | Where the login, main and network-menu services are |
| `0x2006` | `0x2007` | Server clock, Unix seconds, big-endian |
| `0x2008` | `0x2009`, `0x200a`, `0x200b` | Message of the day, one packet per item |
| `0x2200` | `0x2201`, `0x2203` | Ranking URLs. Empty is a complete answer |

Until this answers, a retail client never reaches a login screen.

## Does this carry forward to PES 2020 and later?

The role does, the encoding does not.

| Layer | Module | Applies to |
|---|---|---|
| What is served | `config` | Every generation |
| Binary on port 10881 | `binary` | PES5, WE9, PES6, WE2007 |
| HTTP gate | `gate` | PES 2013, and probably 2020+ |

The captured PES 2013 session shows both jobs already on HTTP by then:
`POST /ntl/api/GateInfo.php` for the server list, `GET .../info_en.txt` for the
message of the day. The PES 2019 and 2020 executables carry those same two
hostnames under the newer domain (READ, their GateInfo URL lists), so the 2020
generation is very likely still on that shape rather than back on a binary service.

`gate` parses the request, which the capture contains. It does **not** produce a
response, which the capture does not: the plaintext request was answered with a
`301` to HTTPS and the client then closed without repeating it. `gate::respond`
returns `Unresolved` on purpose, and a test asserts it, so the day someone
implements a guess the test fails.

## Verification

`tests/verified.rs` compares our bytes against a captured PES6 news session
in `corpus/news/`, recorded from a recorded session. Our side
is rebuilt from the recorded provisioning values rather than from the
captured bytes, so the comparison is not circular.

```sh
cargo test -p pes-service-news
```

## The trap in here

PES5 and PES6 answer `0x2005` (server list) **with different service codes in
a different order** (observed):

| Role | PES5 code | PES6 code | PES5 position | PES6 position |
|---|---|---|---|---|
| Main | 2 | 3 | first | second |
| Network menu | 3 | 8 | second | third |
| Login | 1 | 2 | third | first |

The client keys its internal service table on the code, so a PES5 client served
the PES6 codes is pointed at the wrong services. `ServerRole` carries the role and
derives the code per variant. Reading the base class alone gives the wrong answer;
only probing the live service caught it.

## Where news comes from

The message of the day is the one thing an operator changes regularly, and the
last thing they should restart a server to do. So it comes from a provider, and
the request path never touches one.

```
  provider          Refresher::tick          NewsFeed         0x2008 request
  (file, forum) --> (on your timer)   -->  (snapshot)  -->  (reads, no I/O)
```

A client asking for news must not cause a file read, a query or an HTTP request.
`Refresher` polls the provider on its own interval and publishes into a
`NewsFeed`; the request path only ever clones an `Arc` out of that snapshot.

| Provider | What it does |
|---|---|
| `StaticNews` | A fixed list. The default, and never re-read |
| `FileNews` | A plain text file, re-read on the interval |
| `ChainNews` | Tries several in order; falls through failures and empty answers |

A failing provider keeps the previous snapshot rather than clearing it. Empty
news is a visible regression for every player who connects, and a source being
briefly unreachable is not a reason to inflict it.

`Refresher` deliberately spawns nothing. This project's runtime owns its own
scheduling, and a type that spawns a thread is a type that has to be shut down;
`tick` is called from whatever timer the deployment already has.

### The file format

Not a config language. Someone writing a message of the day should not be
escaping quotes.

```
Server maintenance
We will be down on Sunday from 14:00 UTC
for about an hour.
---
New season
Division resets are live.
```

First line of a block is the title, the rest is the body, blocks separated by a
line containing only `---`.
