//! The board's preferences: what Excalidraw keeps in the browser's storage
//! (`APP_STATE_STORAGE_CONF` rows with `browser: true`, `appState.ts` @
//! 3a317b5) that are settings rather than where the user was: 显示提示,
//! 框选模式, 输入设备, 禅模式, 元素属性 (the stats panel and its open
//! sections), 吸附至对象, 箭头绑定, 吸附到中点. They live in the app's
//! preferences (`crate::prefs::Preferences::board`, `BoardPrefs` there), every board opens with them
//! and a change is written back. The grid and the canvas color are the
//! file's (`for_export`); view mode isn't kept (upstream: `browser: false`);
//! the tool and its lock aren't either (where the user was, not a setting).

use crate::prefs::BoardPrefs;
use super::app_state::AppState;

/// A board opening: the app state it starts with.
pub fn load(a: &mut AppState) {
    crate::prefs::prefs().board.apply(a);
    // 飞书's skin: its style for new elements (Excalidraw's is the app state's own)
    let s = super::skin::Skin::current();
    if s != super::skin::Skin::Excalidraw { s.seed(a); }
}

/// After a change to `a`: its preferences written back when they differ
/// from the saved ones (an error comes back for a toast).
pub fn store(a: &AppState) -> anyhow::Result<()> {
    let mut p = crate::prefs::prefs();
    let next = BoardPrefs { skin: p.board.skin.clone(), ..BoardPrefs::of(a) };
    if p.board == next { return Ok(()); }
    p.board = next;
    crate::prefs::save(&p)
}
