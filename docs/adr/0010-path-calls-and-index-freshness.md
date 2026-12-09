# ADR 0010: Path calls match an owner, and a stale index is not silent

Status: accepted

## Context

Two failures were producing answers a developer could trust by mistake.

1. A Rust call `Vec::new()` was linked to any project function or method named `new`, when that name was unique. The evidence class said `Inferred`, but the link was still the wrong function. ADR 0003 already rejected that kind of link for `console.log()`: a wrong link that looks like a link misleads more than a missing one.
2. `tracemark symbols`, `graph`, `explain` and `report` read whatever the last scan stored. After an edit they still answered, with no sign that the files had moved on. An index SQLite could not open (`file is not a database`, or a corrupt file) failed the command instead of being rebuilt. A schema upgrade dropped the tables and then those commands returned an empty project.

`changes`, `review` and the MCP server already rescan. The desktop symbol search does too. The desktop symbol detail view did not.

## Decision

1. A Rust path call stores the path as written (`Vec` in `Vec::new()`, `Cart::<u8>` in `Cart::<u8>::new()`). It is linked only when that path, with generic arguments removed, is exactly the owner in the symbol's qualified name. `Cart.new` matches `Cart::new`. `inner.Bag.make` matches `inner::Bag::make`. `Self::size` matches when the caller is inside that same owner.
2. These do not link, and the note says so: a library path (`Vec::new`), a `use` alias (`Basket::new` for `Cart`), a longer path (`crate::inner::check` when the owner is only `inner`), and `Self` outside a method. The link, when it is made, stays `Inferred`. Matching path text is not rustc name resolution.
3. A removed symbol is "still called" only by call sites that could have meant it. `Vec::new()` is not a caller of a removed `fn new`. `Cart::new()` is still a caller of a removed `Cart.new`.
4. The index schema is 4. Older indexes are dropped and rebuilt, as ADR 0001 allows. Nothing in the index is kept that a rescan cannot recreate.
5. `symbols`, `graph`, `explain` and `report` compare indexed content hashes with the files on disk. If a supported file was added, edited or removed, they return an error and name the paths (up to five, then a count). An index with no files says it is empty. `--allow-stale` prints the saved answers and a warning on stderr; it does not apply when the index is empty, because there is no snapshot to read. Modification times are not used. `changes`, `review` and MCP keep rescanning. The desktop symbol view rescans as well.
6. On open, SQLite errors `NotADatabase` and `DatabaseCorrupt` replace `index.db` (and a `-wal` or `-shm` file beside it). `DatabaseBusy` and `DatabaseLocked` do not: another process may be writing a good index.
7. Symbol ids stay a hash of file path, qualified name and kind. A move or rename still changes the id. Putting the path in the id is what keeps two functions named `main` apart. Following a move needs git rename data inside `scan`, which this change does not add.

## Why

- Filtering on the owner is a few columns and a comparison. It removes a false link without a Rust compiler or a `use` resolver, both of which would claim more than the adapter can establish.
- Refusing a stale query is stricter than a warning, and it matches the product rule that the tool must not present an outdated analysis as the current one. `--allow-stale` keeps the old "read the snapshot" workflow, but only when the user asks, and it says so.
- Replacing a corrupt file is the same idea as the schema rebuild: the index is a cache. Replacing a locked file is not, because the bytes may still be a valid database.

## Consequences

- Fewer Rust links than 0.5.0. `crate::helper()` no longer reaches a unique function `helper` at the crate root. That is a miss, and the printed limitations say so.
- Every query that does not rescan now reads every supported file to hash it. On the 1,500-file measurement in the 0.1.1 notes, an unchanged rescan was about 0.4 seconds. This check is the read half of that, without reparsing.
- JSON for a path call gains an optional `qualifier` field. Other calls omit it.

## When to revisit

- Resolve `use` aliases and `crate::` / `super::` when Rust imports are resolved to files. Until then, keep those calls unresolved.
- Follow file moves in symbol ids when `scan` can see git renames without writing the project's git index.
- Auto-rescan query commands if the hash check becomes slower than a scan on repositories people actually open.
