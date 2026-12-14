<!-- Written for a player installing the client hook, based on what the
     account panel's per-game download buttons produce
     (crates/pes-server/src/game_files.rs) and tools/dnshook/README.md. -->
# Playing on this server

Every PES title needs one small file loaded into the game so it talks to this
server instead of Konami's own, gone-for-years addresses. You do not need to
edit your hosts file, install a certificate, or run anything as administrator.

## 1. Get your files

Log in to the web panel and open your account page. Under **Download your
game's files**, click the button for your game ("PES 2013", "PES 2021", ...).
Each button gives you a zip with three files at its top level:

- `dinput8.dll` - the hook itself, already the right one for that game.
- `pes-dnshook.toml` - already filled in with this server's address, your
  linked Steam account (PES 2015 to PES 2021) and your linked CD keys.
  For PES 2015 and later it also holds a secret that lets a copy of the game
  without Steam play as your linked Steam account, so link your Steam account
  first and keep the files private. "Reset game files secret" on the account
  page replaces it; files downloaded before then stop working.
- `README.txt` - the same steps as below.

PES 2008 has no CD key to enter: its zip carries a private registration code for
your account, which the game's own check accepts. A token reset on the account page
retires an old download. If you have an original PES 2008 key you can link it
on the account page instead.

PES6 needs none either: its zip carries a key issued to your account, which the
game's own check accepts, so the registration code on the game's login screen
is already filled in. Log in with the panel username and the game password. The
issued key shows masked in the "CD keys" list, marked "Issued by the server",
with a "Reset" that replaces it and retires earlier downloads. A PES6 CD key of
your own, added under "Add a new key" on the same card, goes into the zip in its
place; "Remove" on that row returns to the issued key.

The "CD keys" card lists your keys first (game, whether the server issued the
key or it is yours, the masked key, and Reset or Remove), then the "Add a new
key" form for a game that has none yet. PES 2008 and PES6 need no key there.

PES 4 has its own button on the Get Playing page (under "PES 4 matches", in
the "Game files" card): "Download PES4 files". The zip carries your own seat, so
PES 4 finds your match by itself; download it again after resetting your seat.

PES5, WE9 and WE9 LE take a server address typed directly into their own
Direct IP screen; the README in their zip gives it. Their files supply the CD
key you linked.

If `dinput8.dll` is missing from the zip, the server operator has not provided
it: ask them.

## 2. Install it

Extract the zip into the folder that holds the game's `.exe` (for example
`pes2013.exe`), so `dinput8.dll` and `pes-dnshook.toml` sit right beside it.

## 3. Play

Start the game normally and go online as you always would. If it connects,
you are done - there is nothing else to configure per session.

## If it does not connect

- **The game closes immediately with no error.** The hook did not load.
  Double check the DLL is named exactly `dinput8.dll` and sits next to the
  game's `.exe`, not in a subfolder.
- **Nothing happens for a long time, then a network error.** `pes-dnshook.toml`
  may be missing or in the wrong folder - it has to sit right beside
  `dinput8.dll`.
- Anything else: ask whoever runs this server. `docs/setup.md` has the
  operator-facing detail behind everything above, including what each key in
  `pes-dnshook.toml` does, for anyone curious.
