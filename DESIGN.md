# sanitty: design notes

Why sanitty works the way it does, where the code does not say. The [README](README.md)
covers features, keys and configuration.

## Principles

- One full-screen view at a time (code, review, database, terminal). Everything else is a
  popup that disappears when you are done with it.
- Not modal. One key per action, built on Alt: T3's terminal claims many Ctrl keys and may
  claim more, so only the universal Ctrl keys and PyCharm's F-keys remain. Every default
  arrives in both T3 and Ghostty (`sanitty --check-keys`).
- Keyboard first; the mouse works in the editor and scrolls lists.
- Every action is in Search Everywhere, the safety net for keys a terminal swallows.
- No per-terminal key profiles, so muscle memory stays the same everywhere.

## Free keys

119 keys arrive in both terminals and are bound to nothing; these are the pool for new
bindings. Prefer Alt, then Ctrl+Alt.

- Alt: 2, 3, 4, 5, 7, 0, `-`, `=`, Backspace; O, P, `[`, `]`, `\`; `;`, `'`,
  Z, X, C, V, M
- Ctrl+Alt: Q, W, E, R, T, Y, U, I, O, P; S, D, F, H, K, L; Z, X, C, V, N, M;
  Shift+N; Up, Down, Left, Right
- F-keys: F4, F5, F7, F9, F10, F11, F12; Shift+F1, F2, F4, F5, F7, F9, F10, F11, F12;
  Ctrl+F1 to F5, F7 to F12; Alt+F1, F2, F3, F5, F6, F8 to F12
- Ctrl (avoid, see above): E, R, T, Y, U, O, P, `]`, `\`, D, G, K, L, `;`, `'`, `.`, `/`,
  PageUp, PageDown, Up, Down
- Ctrl+Shift (last resort: older terminals fold it into Ctrl+letter): R, Y, S, G, H, K,
  L, X, B, M
- Shift: Tab, Enter, Delete

Without the kitty keyboard protocol (tmux, older terminals) Ctrl+Alt+J arrives as Alt+Enter
(Run SQL) and Ctrl+Shift+Z as Ctrl+Z (undo); T3 and Ghostty send both as themselves.
Ctrl+I, Ctrl+M, Ctrl+H and Ctrl+[ also arrived in both, but only because both speak the
kitty keyboard protocol: everywhere else (tmux, older terminals) they are Tab, Enter,
Backspace and Esc, so they are left out. Not usable: Ctrl+Space, F6 and Ctrl+Shift+C (T3
swallows them; Ctrl+Shift+C reaches no program in T3's terminal, checked 2026-11-26),
Alt+Left/Right (arrive as Alt+B/F in T3), Ctrl+digits (T3), Ctrl+Enter, Ctrl+`,`,
Ctrl+0, Ctrl+`-`, Ctrl+`=` (Ghostty), Alt+F4 (closes the window), Alt+Space (opens
Espanso on Robin's desktop, though it arrived in both terminals).

## Database safety

- Anything not known to only read is a write, unknown statements too. A write shows its
  exact SQL and asks first; Enter only runs it once every line has been on screen. A write
  never runs again by itself.
- What counts as a read is decided per engine: a backslash escapes a quote only in MySQL
  and Postgres `E'...'` strings, MySQL's `/*! ... */` is code, `#` starts a comment in MySQL
  only, and a SQLite `PRAGMA` with an argument only reads when it is one that reports.
- A cell can be edited when the server says its column is a table's and that table's primary
  key is in the result. The `UPDATE` is undone unless exactly one row changed. It is refused
  when a key value is NULL, a key column is in the result twice, or the table is in the
  query more than once (the server names the table, not which use of it).

## Review state

One file per repository in `~/.local/state/sanitty/`, so nothing shows up in the repo. Its
name holds an FNV-1a hash of the repository path, the same in every build. It is written in
one step and merged with what another sanitty wrote meanwhile; a file that cannot be read is
kept aside as `...broken-<time>.json`. A comment stays on its line while that line's text is
still in the diff.

## Language servers

- Python runs ty for types and navigation with ruff alongside for lint and format. ty is
  still beta, so basedpyright, pyright and pylsp stay as fallbacks.
- A server in the project's venv wins over one on PATH, and either runs with that venv
  activated, so imports resolve to the project's packages.
- A server that stops is started again, unless it stopped more than three times in a minute.
- `karet-lsp` is a fork with two fixes: see
  [SANITTY-PATCH.md](crates/sanitty-karet-lsp/SANITTY-PATCH.md).

## Colouring

- A file keeps its syntax tree, so an edit reparses only what it touched. Languages karet
  colours too little of (`tshl.rs`) are reparsed whole.
- karet builds every embedded layer again on each edit, which takes seconds in a large Rust
  file with doc comments. Rust has its own colouring (`rusthl.rs`): karet's layers are made
  only for the doc comments and macros an edit reaches.
- Files from 128 KB on are coloured on their own thread (`recolour.rs`): an edit moves the
  existing colours along at once and the exact ones follow. In a 3.6 MB Rust file a key is
  on screen within about 10 ms and its colours about 20 ms later.
- CSV files are coloured for the lines on screen only, at each draw: a 20 MB file has
  millions of coloured fields. Only the first 1,000 bad rows are kept as problems, since a
  header that misses a name makes every row bad. A key takes 30 to 40 ms at 20 MB.
- karet's theme loader leaves what a theme file cannot set at its dark palette. For a light
  theme those colours are corrected after drawing (`theme.rs`).
