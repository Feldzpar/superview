//! Pictures a log pulls in by name with UseSequence (logos, tool sketches). A log that uses one
//! that is not here is drawn without it, with a warning.

/// Named pictures a log can pull in with UseSequence. None are built in: logs normally carry
/// their own drawings, and the shared pictures of other programs are theirs to supply.
const FILES: &[(&str, &[u8])] = &[];

/// The library file called `name` (any case, with or without ".pds").
pub fn get(name: &str) -> Option<&'static [u8]> {
    let n = name.trim().to_lowercase();
    let n = n.rsplit(['/', '\\', ']', ':']).next().unwrap_or(&n);
    let n = n.strip_suffix(".pds").unwrap_or(n);
    FILES.iter().find(|f| f.0 == n).map(|f| f.1)
}
