<!-- Read statically from a dump of the running PES 2013 client (base 0x400000), 2026-09-26. Decompiles referenced by name (p2p-*.c, ms*.c, su*.c) were scratch output of tools/ghidra/decompile and are not kept; every address can be decompiled again. -->
# PES 2013 NTL peer-to-peer handshake (UHP), read from the client

Source: `pes13-online.bin` (running-client dump, base 0x400000, VA = 0x400000 + file offset).
Every fact below is static. OBSERVED = read from the code at the named address.
INFERRED = follows from code but one link was not read end to end.

## 1. RP_P2P_HEADER (0x9090), 24 bytes

Field-name table: `0x4b1fd0` (jump table 0x4b208c, index = field id - 1):
1 TO, 2 FROM, 3 SEQ, 4 SIGN, 5 SOFTWARE, 6 LIFETIME, 7 TRANSPORT, 8 DF, 9 USERNAME,
10 REALM, 11 NONCE, 12 INTEGRITY, 13 XPEERADDR, 14 CHANNEL, 15 PAD16, 16 DATA,
17 USER_ID, 18 SESS_ID, 19 CHANGE_ADDRESS, 20..25 O573_*, 32 REF_XADDR, 33 REF_ADDR,
34 RESPONSE_PORT, 35 UHP_FINALIZE_RET. (OBSERVED)

Wire layout, from every builder (Connect 0x4b54a0, KeepAlive 0x4b59a0, UhpFinalize 0x4b3600,
replies in RecvHandler 0x4b5ee0) and from the parser `0x4c0980` (OBSERVED, both sides agree):

| off | size | field | encoding | value in the builders |
|---|---|---|---|---|
| 0 | 2 | TO   | u16 BE | transport+0x18c |
| 2 | 2 | FROM | u16 BE | transport+0x188 |
| 4 | 4 | SEQ  | u32 BE | always 0 in these builders |
| 8 | 16| SIGN | raw    | own sign, global 0x19ec6ac |

Parsed object (0x1c bytes, vtable 0x153b20c): +4 TO, +6 FROM, +8 SEQ, +0xc SIGN[16]. (OBSERVED)

TO values: 0x100 / 0x200 / 0x400 = the receiver's host / reflexive / relayed address.
FROM values: 1 = sent from own socket directly, 2 = sent through own TURN relay.
(OBSERVED: game calls AddCandidate at 0x10e30a3/0x10e30c1/0x10e30df with 0x100=host_addr,
0x200=reflexive_addr, 0x400=relayed_addr; transport ctor 0x4b1210 uses the relay address
0x19ec698 when FROM==2; FUN_004b19f0 only accepts FROM in {1,2}, TO in {0x100,0x200,0x400}.)
Captured `02 00 00 01` = TO 0x200 (peer's reflexive) FROM 1 (direct).

SIGN (the "0x31"): own sign = `sprintf("%d", own pid)` NUL-padded to 16 bytes, so pid 1 ->
`31 00 x15`. OBSERVED: 0x591080 / 0x628d70 call 0x54cd90 (sprintf fmt "%d" at 0x140b9d8)
on the own pid then strcpy_s(state+0x14, 16); game passes that 16-byte buffer to StartUHP
(0x10e2c40 -> vtbl+0x58 -> 0xd14e60 -> 0xd194e0, mode 0 = memcpy) which stores it in
0x19ec6ac (0xd1474c). The 0x31 in NAT type 0x10300031 is unrelated.
Peer sign = `sprintf("%d", peer pid)` padded to 16: INFERRED-strong. FUN_010e3e60 writes
`sprintf("%d", pid)` at member record +8; 0x10e3030 strcpy_s's record +8 into a 16-byte
buffer and passes it to AddPeer (vtbl+0x48 = 0xd161d0, len must be 0x10, mode 0), which
stores it; 0xd144b0 copies it to transport+0x214. For pid 900: `39 30 30 00 x13`.

AddPeer (0xd161d0) rejects the peer (0xe000003) unless (flags & 0x10); flags = the
member's ntl_nat_type (0x10e3089 pushes record+0x1c). OBSERVED.

## 2. STUN methods and receive dispatch

Method names, 0x4b2160 (OBSERVED): 0x001 BINDING, 0x003 ALLOCATE, 0x004 REFRESH, 0x006 SEND,
0x007 DATA, 0x008 CREATEPERMISSION, 0x009 CHANNELBIND, 0x00a CONNECT, 0x00b CONNECTIONBIND,
0x00c CONNECTIONATTEMPT, 0x801 RT_ACK, 0x802 RP_HEARTBEAT, 0x803 RP_ENTRY, 0x804 RP_INFO,
0x805 RP_APPROVAL, 0x806 RP_EXIT, 0x807 RP_DATA_CAST, 0x808 RP_SYNC, 0x809 RP_P2P_SYNC,
0x80a UHP_FINALIZE. Classes (0x4b2120): 0x000 REQUEST, 0x010 INDICATION, 0x100 SUCCESS_RESP,
0x110 ERROR_RESP. SendStunMsg (0x4b2940) writes type = method | class (plain OR, no RFC bit
interleave), so UHP_FINALIZE request = 0x080a, its success = 0x090a. (OBSERVED)

SendStunMsg varargs: after (sock, txn, 0x10, class, method, transport) come attribute groups
`type, nfields, {field_id, enc, size, value}*` ending with 0x9999. enc 1=u8, 2=u16 BE,
3=u32 BE, 4/5/8/9=raw bytes. 0x9091 RP_RELIABILITY is NOT put on the wire; it configures a
local retransmit object (schedule table 0x1634720, cumulative 0.5/1.5/3/5/7.5/10.5 s; timeout
callback 0x4b3260). (OBSERVED)

Dispatcher `0x12f2110` parses attributes (0x9090 via 0x4c0980; 0x9097/0x909a/0x909d as u32 BE
via 0x4c0ed0; 0x9091/0x9093/0x909c raw) then walks 5 slots of (filter 0x19ec524[i],
handler 0x19ec538[i]). Slots set by 0xd141f9 / 0x4b546e (OBSERVED):
- filter 0x4b5ed0 (class bit 0x100 clear) -> **RecvHandler 0x4b5ee0** (peer requests)
- filter 0x4b5490 (class bit 0x100 set)   -> **0x4b57c0** (responses): matches txn (16-byte
  cookie+id compare, 0x4b5320), cancels retransmit, calls 0x4b5c20.

RecvHandler 0x4b5ee0 (OBSERVED):
- Needs a 0x9090 attribute, else drops silently.
- Finds the transport with 0x4b4f00 -> 0x4b4c30: incoming (TO,FROM) must map to local
  (FROM,TO): (0x100,1)->(1,0x100); (0x200,1)->(1,0x200); (0x200,2)->(1,0x400);
  (0x400,1)->(2,0x200); (0x400,2)->(2,0x400). Then the first dword of the receive-address
  struct must equal transport+0x88 (INFERRED: address family, 1 = IPv4; IP/port not
  compared), and **SIGN must equal transport+0x214 (the peer's sign), 16 bytes**. No match ->
  silent drop.
- method 0x80a: raises event 0xe5000e08 (callback fills peer state), replies 0x090a with
  UHP_FINALIZE_RET (0x909d, u32) + RP_P2P_HEADER. Value: peer state <2 -> 0x40001;
  2..3 -> 0x40002; 4 and transport CONNECTED -> 0x40000 if transport+0x178==4 else 0x40002;
  4 not connected -> 0x40003.
- any other method (Binding): sets transport+0x22c |= 1 ("peer's request seen") and replies
  0x0101 with RP_P2P_HEADER (own TO/FROM/SIGN), plus RP_RELIABILITY_ECHO 0x909c (copy of the
  request's 0x9091 value) if the request carried 0x9091, plus PADDING 0x26 echo if present.
- then 0x4b4d40 (below).

Response handler 0x4b5c20 (OBSERVED): only class 0x100 is acted on; attributes of a Binding
success are ignored except 0x909c. Binding success sets transport+0x1a0 = now + 20 s
(keepalive deadline, 0x16348b8 = 20,000,000 us) then calls 0x4b4d40. UHP_FINALIZE success:
reads 0x909d: 0x40000 -> +0x210=1 (finalized); 0x40001/0x40003 -> status 0xe3 BAD_ROUTE,
drop; 0x40002 -> +0x210=-1 (resend later).

## 3. What makes a peer connected

`0x4b4d40` (OBSERVED): transport status 4 (UDHP) becomes 6 (CONNECTED), or 5 if FROM==2,
only when **both** (a) a success response to our Binding Request arrived (+0x1a0 != 0) and
(b) a Binding Request from the peer was accepted (+0x22c != 0). Then event 0xe5000e01 to
NTL callback 0xd18bb0. Status names 0x4b0ae0: 0 NONE, 1 INIT, 2 ALLOC_PERM, 3 ACCEPTABLE,
4 UDHP, 5 ALLOC_CHNL, 6 CONNECTED, 7 CLOSED, 8 RESTRAINED, 0xe1 TIMEOUT, 0xe2 CLASH,
0xe3 BAD_ROUTE. Peer status names 0x4b0770: 1 NONE, 2 INIT, 3 UDHP, 4 CONNECTED, 5 TIMEOUT,
6 ERROR_DISCONNECTED.

The phantom answered (a) and never sent (b); that is why p2p_player_num stayed 1.

Sequence the phantom (pid 900) must run (INFERRED from the above, not yet tested):
1. Answer the client's 0x0001 with 0x0101, same txn (already works; header optional).
2. Send its own Binding Request to the client's NTL socket, while the client's transport is
   still UDHP:
   `00 01 00 1c 21 12 a4 42 <12-byte txn>  90 90 00 18  02 00 00 01  00 00 00 00
   39 30 30 00 00 00 00 00 00 00 00 00 00 00 00 00`
   (TO/FROM mirror what the client sent; SIGN = "900"). Retransmit until answered.
   The client replies 0x0101 with its header and marks the transport CONNECTED.
3. NTL then runs UHP finalize (driver 0xd19b80): for each CONNECTED peer with +0x210==-1 it
   sends UhpFinalize (0x4b3600): request **0x080a** with RP_P2P_HEADER, and loops (100 ms)
   until every peer has +0x210==1. Reply **0x090a**, same txn, with
   `90 9d 00 04 00 04 00 00` (0x40000). 0x40002 makes it resend; 0x40001/0x40003 drop the
   route.
4. After that the client sends KeepAlive (0x4b59a0): 0x0001 with RP_P2P_HEADER (and local
   0x9091), every 20 s; answer each with 0x0101 or the transport times out (0x4b3260).
   The phantom may also send its own 0x080a; the client answers per section 2.

## 4. Log strings

`0x153a248` `${"SendStunMsg":"[ %s ][ %s ] to [ %s:%d ][ %d bytes ]","tid":...,"act":"%s"}`
(act = 0x153a618 "Connect", 0x153a620 "KeepAlive", 0x153a2a4 "UhpFinalize",
0x153a62c "UhpFinalizeHandler", 0x153a640 "RecvHandler");
`0x153a3e0` PeerDump (`peerId`, `natType`, `status`, `sign` as %08x x4, `exSessKey`);
`0x153a458` TransportDump_via_%s_ept_%s (`appTo`,`sendTo`,`channel`,`prio`,`status`,`rtt`);
0x153a2bc ST_UHP / 0x153a2c4 ED_UHP (NTL events 0x203/0x204, 0x4b3910), 0x153a2b0 ADD /
0x153a2b4 REMOVE (0x101/0x102); 0x1539abc.. START/KEEP/STOP_UDP_HOLE_PUNCHING_COMPLETE/
ERROR/ABORTED; 0x14fefb4 udpHolePunchingThread. PeerDump prints the sign the client stores
for each peer, so reading the NTL log (a local client-run script) after a run would confirm the
peer-sign inference directly.

## Not determined
- Why the client chose TO=0x200 (reflexive) and not 0x100 for the phantom.
- The exact receive-address struct passed as the RecvHandler's third argument (only its
  first dword is compared).
- Transport priority: 0x16346fc table [FROM-1][TO] = 1000/10000/16000, -1/16000/26000
  (plus RTT); lower wins in 0x4b1d10. Not needed for connection.
