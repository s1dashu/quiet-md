//! Settings › 编辑 › 拼写和语法: the two checks, the language, and the
//! user's dictionary (学习拼写's words: add, remove).

use crate::design::Input;
 use crate::l10n::tr; 
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// Each window's 添加单词 field (made when its 编辑 page is first shown).
    pub(crate) static FIELDS: RefCell<HashMap<EntityId, (Entity<Input>, Subscription)>> = RefCell::new(HashMap::new());
}

/// Why there is no checking here, said where its switch would be.
pub(crate) fn unavailable() -> &'static str {
    if cfg!(target_family = "wasm") {
        tr("网页版的文字直接画在画布上，浏览器自带的拼写检查只作用于网页里的输入框，用不到这里。需要拼写检查请用桌面版。", "The web version draws its text on a canvas, and browsers spell check only their own text boxes, so it can’t check here. Use the desktop app for spell checking.")
    } else if cfg!(target_os = "linux") {
        tr("没有找到系统的拼写检查库。安装 Enchant（enchant-2）或 Hunspell，以及对应语言的 hunspell 词典，然后重新打开 Quiet。", "No system spell checker was found. Install Enchant (enchant-2) or Hunspell and a hunspell dictionary for your language, then reopen Quiet.")
    } else if cfg!(target_os = "windows") {
        tr("这台电脑的 Windows 没有提供拼写检查服务（需要 Windows 8 或更新版本）。", "This copy of Windows offers no spell checking service (Windows 8 or later has one).")
    } else if cfg!(target_os = "android") {
        tr("系统的拼写检查已关闭或没有安装。在系统「设置 › 系统 › 语言 › 拼写检查工具」里打开，然后重新打开 Quiet。", "The system’s spell checker is off or missing. Turn it on in the system’s Settings › System › Languages › Spell checker, then reopen Quiet.")
    } else {
        tr("这台设备的系统没有提供拼写检查服务。", "This system offers no spell checking service.")
    }
}
