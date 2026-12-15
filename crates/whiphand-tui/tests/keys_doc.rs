//! The key tables in `docs/reference/terminal-ui-keys.md` must be what the
//! keymap generates. `WHIPHAND_UPDATE_TUI_KEYS=1` rewrites them.

use std::path::PathBuf;

const BEGIN: &str = "<!-- BEGIN GENERATED: the keymap. WHIPHAND_UPDATE_TUI_KEYS=1 cargo test -p whiphand-tui --test keys_doc -->\n";
const END: &str = "<!-- END GENERATED -->";

#[test]
fn the_key_tables_are_current() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/terminal-ui-keys.md");
    let have = std::fs::read_to_string(&path).unwrap();
    let start = have
        .find(BEGIN)
        .expect("the page has no BEGIN GENERATED marker")
        + BEGIN.len();
    let end = start
        + have[start..]
            .find(END)
            .expect("the page has no END GENERATED marker");
    let want = format!(
        "{}\n{}\n{}",
        &have[..start],
        whiphand_tui::view::keymap::markdown(),
        &have[end..]
    );
    if std::env::var_os("WHIPHAND_UPDATE_TUI_KEYS").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    assert!(
        have == want,
        "{} is stale: run `WHIPHAND_UPDATE_TUI_KEYS=1 cargo test -p whiphand-tui --test keys_doc`",
        path.display()
    );
}
