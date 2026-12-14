# What PES 2017 calls its own online code

Every polymorphic class in an MSVC binary names itself, in a type descriptor
that survives whatever else is packed. `PES2017.exe` resists the usual
approaches - the strings that name interesting code have no absolute
references, so cross-referencing finds nothing - and this is the way in that
works. `tools/rtti-pe32.py` exists for the same reason.

Regenerate with:

    strings -n 6 PES2017.exe | grep -E '^\.\?AV.*@onlinelogin@@' | sort -u
    strings -n 6 PES2017.exe | grep -E '^\.\?AVOnline.*@process@@' | sort -u

These are names, not code: facts about a Konami binary, of the same kind as a
port number or a field name.

## The login sequence, in full

Thirty-one classes in `onlinelogin`. This is the state machine a client walks
between pressing an online mode and being logged in, and it is the most useful
list in this file because it says what a server has to satisfy and roughly in
what order.

| Class | What it is |
|---|---|
| `TaskStart`, `TaskLoginManager`, `TaskEnd`, `TaskError` | The driver and its two exits |
| `TaskConnectBase` | Shared connection behaviour |
| `TaskConnectGate` | The gate, on 10000 |
| `TaskConnectAccount`, `TaskConnectAccount2` | The `ACCOUNT` context |
| `TaskConnectMenu`, `TaskConnectMenu2` | The `MENU` context |
| `TaskGetCommonInformation` | |
| **`TaskGetEura`** | **The terms fetch. "Eura" is EULA** - see `ProcessOnlineInformationGetEura.cpp` |
| **`TaskCheckEula`** | Checks them, separately from fetching them |
| `TaskGetGlobalInformationList`, `TaskGetGlobalInformationBodyText` | `CMD_GET_GLOBALINFOTITLELIST` and the body behind each entry |
| `TaskGetPrivateInformationList`, `TaskGetPrivateInformationBodyText` | The per-player equivalent |
| `TaskSendPCSpec` | What the `PC_SPEC` URL kind is for |
| `TaskApplyLiveUpdate` | The live-data files |
| `TaskQualityTest` | Network quality; see `crates/pes-stun` |
| `TaskWarningNat`, `TaskWarningManner` | Two warnings it can raise |
| `TaskSaveSystemData` | |
| `TaskUrgentAnnouncementManager` | |
| `MenuAgreement` | The screen that accepts the terms |
| `MenuKonamiId` | The Konami ID screen |
| `MenuCreatingUserData` | First-run account creation |
| `MenuInformationList`, `MenuInformationNotice`, `MenuInformationNoticeTask` | The notice screens |
| `MenuUrgentAnnouncement` | |

Three things worth drawing out.

**The three `TaskConnect*` classes match the three `svrtype` values** this server
advertises in `CMD_GET_SVRLIST` - `GATE`, `ACCOUNT`, `MENU` - which is
independent confirmation that a list naming those three is the right shape, and
that the `2` suffixed pair are reconnections rather than different services.

**Fetching the terms and checking them are separate tasks.** `TaskGetEura` gets
the document and `TaskCheckEula` decides about it, so a server that satisfies
the first has not necessarily satisfied the second, and the two will fail
differently.

**`TaskSendPCSpec` and `TaskApplyLiveUpdate` are login-time**, not
mode-time. They sit in the same sequence as the gate connection, which is why
the `PC_SPEC` and live-data URL kinds appear in a list handed out before any
mode is chosen.

## The process classes

Around three hundred `Online*` classes in `process`, which between them name
every online flow the title has. Not reproduced in full - the command above
regenerates them - but the groups are worth knowing, because each is a
different server surface:

- `OnlineLogin*`, `OnlineInformation*`, `OnlineLanguage`, `OnlineLogout`,
  `OnlineMaintenanceInfo` - the login and notice path.
- `OnlineQuick*` - quick match: `OnlineQuickStartSearching`,
  `OnlineQuickEndSearching`, `OnlineQuickCancel`, `OnlineQuickTeamSync`,
  `OnlineQuickPreMatchSettings`. This is the flow PES 2021's
  `CMD_START_MATCHING` and `CMD_WATCH_MATCHING` belong to.
- `OnlineLobby*` - rooms and lobbies, split three ways into `Base`, `Free` and
  `Multi` variants.
- `OnlineMyClub*` - by far the largest group, and the one behind
  `OnlineMyClubGetEula`, a myClub-specific terms fetch distinct from
  `TaskGetEura`.
- `OnlineDivisionMatch*`, `OnlineCompe*`, `OnlineEvCompe*` - divisions and
  competitions.
- `OnlineGuest*`, `OnlinePlayerInfo*`, `OnlineUserList*` - profiles and guests.
- `OnlineDataPackDownload*` - the data-pack prompt a client shows when the
  advertised `dlc_version` is ahead of what it has installed.
