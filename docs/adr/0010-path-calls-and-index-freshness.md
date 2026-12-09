# ADR 0010: Path calls match an owner, and a stale index is not silent

Status: accepted

## Context

Two failures were producing answers a developer could trust by mistake.

1. A Rust call `Vec::new()` was linked to any project function or method named `new`, when that name was unique. The evidence class said `Inferred`, but the link was still the wrong function. ADR 0003 already rejected that kind of link for `console.log()`: a wrong link that looks like a link misleads more than a missing one.
2. `tracemark symbols`, `graph`, `explain` and `report` read whatever the last scan stored. After an edit they still answered, with no sign that the files had moved on. An index SQLite could not open (`file is not a database`, or a corrupt file) failed the command instead of being rebuilt. A schema upgrade dropped the tables and then those commands returned an empty project.

`changes`, `review` and the MCP server already rescan. The desktop symbol search does too. The desktop symbol detail view did not.

## Decision

1. A Rust path call stores the path as written (`Vec` in `Vec::new()`, `Cart::<u8>` in `Cart::<u8>::new()`). It is linked only when that path, with generic arguments removed, is exactly the owner in the symbol's qualified name. `Cart.new` matches `Cart::new`. `inner.Bag.make` matches `inner::Bag::make`. `Self::size` matches only when the caller symbol is a method and that method's owner is the same. A function inside `mod Cart` is not a method, so its `Self` does not match a type named `Cart`.
2. These do not link, and the note says so: a library path (`Vec::new`), a `use` alias (`Basket::new` for `Cart`), a type alias (`type Bag = Cart` then `Bag::new()`), a longer path (`crate::inner::check` when the owner is only `inner`), `Self` outside a method, and `Self` in a function nested inside a method. The link, when it is made, stays `Inferred`. Matching path text is not rustc name resolution. `impl Price for Item` is indexed under `Item`, because that is the type written on the impl, not under the trait.
3. A removed symbol is "still called" only by call sites that could have meant it. `Vec::new()` is not a caller of a removed `fn new`. `Self::size()` inside a module is not a caller of a removed method `Cart.size`. `Cart::new()` is still a caller of a removed `Cart.new`.
4. The index schema is 5. Older indexes are dropped and rebuilt, as ADR 0001 allows. Nothing in the index is kept that a rescan cannot recreate. Schema 5 adds `scan_state`, one row set inside the scan transaction. That row is how an empty database (just created, just replaced, or just rebuilt) is told apart from a scan that finished and found no supported files.
5. `symbols`, `graph`, `explain` and `report` compare indexed content hashes with the files on disk. If no scan has committed, they return an error even when the tree has no supported files and even when `--allow-stale` is set: there is no snapshot to read. If a scan has committed and a supported file was added, edited or removed, they return an error and name the paths (up to five, then a count). `--allow-stale` then prints the saved answers and a warning on stderr, including when that saved scan indexed zero files. Paths the walk could not read are a warning on stderr (`the index may be incomplete`); they do not by themselves make the index stale. Modification times are not used. JSON for these commands is either a full document on stdout with exit 0, or no document and an error on stderr. `changes`, `review` and MCP keep rescanning. The desktop symbol list and symbol view rescan as well, and both return the paths that could not be read.
6. On open, SQLite errors `NotADatabase` and `DatabaseCorrupt` replace `index.db` (and a `-wal` or `-shm` sibling) after an exclusive `index.db.recovering` file is created in the same directory. Schema creation then runs in an exclusive SQLite transaction that reads `user_version` again, so two openers do not both execute `CREATE TABLE`. A second process that finds that file leaves the database alone and returns an error. A lock file older than 30 seconds is taken, so a crash does not block recovery forever. `DatabaseBusy` and `DatabaseLocked` do not replace anything: the opener waits one second, then returns the error. Two processes opening the same garbage file can instead see a disk or "readonly" error. That file is replaced only when it does not begin with the SQLite header `SQLite format 3`. A file that has the header is left in place. `.tracemark`, `index.db`, and the `-wal`, `-shm` and `.recovering` names are refused when they are symbolic links or not the expected kind of file, and they are not deleted. Project source files are never deletion targets.
7. Symbol ids stay a hash of file path, qualified name and kind. A move or rename still changes the id. Putting the path in the id is what keeps two functions named `main` apart. Following a move needs git rename data inside `scan`, which this change does not add.

## Why

- Filtering on the owner is a few columns and a comparison. It removes a false link without a Rust compiler or a `use` resolver, both of which would claim more than the adapter can establish.
- Refusing a stale query is stricter than a warning, and it matches the product rule that the tool must not present an outdated analysis as the current one. `--allow-stale` keeps the old "read the snapshot" workflow, but only when a scan has actually committed.
- Replacing a corrupt file is the same idea as the schema rebuild: the index is a cache. Replacing a locked file is not, because the bytes may still be a valid database. The recovery lock stops two processes from deleting a database the other one just created. Refusing a symlink is the same rule as the walker, which does not follow links out of the project.

## Consequences

- Fewer Rust links than 0.5.0. `crate::helper()` no longer reaches a unique function `helper` at the crate root. `Self::f()` inside a nested function is also unresolved, even though rustc would still see `Self`. Those are misses, and the printed limitations say so.
- Every query that does not rescan now reads every supported file to hash it. On the 1,500-file measurement in the 0.1.1 notes, an unchanged rescan was about 0.4 seconds. This check is the read half of that, without reparsing.
- JSON for a path call gains an optional `qualifier` field. Other calls omit it.
- The freshness check and the query are two steps. A file written after the check and before the query is not seen. A file edited while `scan` is reading some other file is not seen until the next scan. The bytes of one file are read once, so that file's hash and its parse describe the same bytes. An ignore-file edit is visible to the next freshness check or scan, not to a query that already passed. These races are not closed: closing them would need a snapshot of the tree, which this index does not take.
- `Index::freshness` can report a path as both unreadable and removed when a directory that used to be indexed can no longer be listed. The query is then stale, because the indexed file is no longer visible, and the warning says the walk was incomplete.

## When to revisit

- Resolve `use` aliases, type aliases and `crate::` / `super::` when Rust imports are resolved to files. Until then, keep those calls unresolved.
- Link `Self` inside a function nested in a method when that can be done from the scope stack without claiming rustc resolution.
- Follow file moves in symbol ids when `scan` can see git renames without writing the project's git index.
- Auto-rescan query commands if the hash check becomes slower than a scan on repositories people actually open.
- Replace the recovery lock file with a lock that the operating system drops when the process dies, if a crash during the 30 second window becomes a real problem.
