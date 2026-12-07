//! Feishu in the interface (docs/design/feishu-sync.md §7): its section of Settings › Sync, the
//! 添加同步 and 从飞书链接新建 dialogs, the sidebar's mark, the words for states, and
//! the card a Feishu-only block shows as. Everything here reads [`Feishu::view`] and calls
//! [`Feishu`]'s actions; nothing talks to Feishu itself.

use super::{Conn, Feishu, Target, View};
use crate::app::Workspace;
use crate::design::{Avatar, Button, ButtonSize, Card, Dialog, Field, Item, Notice, Segment, Segmented, Spinner, StatusDot, Switch, color, geo, icon};
use crate::input::{TextField, TextFieldEvent};
use crate::design::Pointer;
use crate::settings::{group, tr};
use crate::ui::TipExt;
use fdl_core::remote::feishu::state::{Reason, SyncState};
use fdl_core::remote::feishu::Error;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::{HashMap, HashSet};

/// A node (or a My Space folder) in the add-sync dialog's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node { pub token: String, pub title: String, pub has_child: bool, pub url: String, pub folder: bool }

// ------------------------------------------------------------ words

/// Why something didn't go, in the person's words.
#[cfg_attr(target_family = "wasm", allow(dead_code))] // only the runtime words them
pub fn error_text(e: &Error) -> String {
    match e {
        Error::Offline(_) => tr("连不上飞书，请检查网络。", "Couldn’t reach Feishu. Check your connection.").into(),
        Error::Auth(_) => tr("需要重新连接飞书。", "Connect Feishu again.").into(),
        Error::NotFound(_) => tr("飞书上找不到它，或者这个账号看不到。", "Feishu can’t find it, or this account can’t see it.").into(),
        Error::RateLimited { .. } => tr("飞书限流，稍后自动重试。", "Feishu asked to slow down; trying again shortly.").into(),
        Error::Rejected => tr("飞书上刚有改动，稍后再试。", "It just changed on Feishu; trying again shortly.").into(),
        Error::Upgrade => tr("请更新 Quiet 后继续同步。", "Update Quiet to keep syncing.").into(),
        Error::Quota(m) | Error::Local(m) | Error::Other(m) => failure_text(m),
    }
}

/// Why one page didn't sync, as the engine put it: Feishu's well-known refusals said plainly.
pub fn failure_text(why: &str) -> String {
    // api::CROWDED (not built for the web).
    if why.starts_with("Feishu 131003:") { return tr("这个位置下的页面太多（飞书上限 2000）", "Too many pages in this place (Feishu allows 2,000)").into() }
    why.to_string()
}

fn reason_text(r: &Reason) -> String {
    match r {
        Reason::SignIn => tr("重新连接飞书", "Connect Feishu again").into(),
        Reason::ReadOnly => tr("飞书拒绝了这次修改：没有编辑权限", "Feishu turned the edit down: no permission to edit").into(),
        Reason::Gone => tr("飞书上的位置不在了，或者这个账号看不到", "The place on Feishu is gone, or this account can’t see it").into(),
        Reason::Unsyncable { items } => crate::localized_count!(items.len(), "{} 处内容飞书没有收下", "Feishu didn’t take {} item", "Feishu didn’t take {} items", items.len()),
        Reason::Upgrade => tr("请更新 Quiet", "Update Quiet").into(),
        Reason::Local { message } => crate::localized_format!("这个文件夹读写不了：{}", "This folder can’t be read or written: {}", message),
        Reason::Other { message } => message.clone(),
    }
}

/// A folder's state as one line: 已同步 · 2 分钟前, 正在同步 12/80, 离线, 需要处理：….
pub fn state_line(c: &Conn) -> String {
    if c.paused { return tr("已暂停", "Paused").into() }
    match &c.state {
        SyncState::Off => tr("未同步", "Not syncing").into(),
        SyncState::Synced { at } => crate::localized_format!("已同步 · {}", "Synced · {}", crate::cloud::ui::ago(*at)),
        SyncState::Syncing { wait: Some(_), .. } => tr("飞书限流，稍后自动重试", "Feishu asked to slow down; trying again shortly").into(),
        SyncState::Syncing { done, total, .. } if *total > 0 => crate::localized_format!("正在同步 {}/{}", "Syncing {}/{}", done, total),
        SyncState::Syncing { .. } => tr("正在同步…", "Syncing…").into(),
        SyncState::Offline => tr("离线，联网后自动同步", "Offline; syncs when you’re back online").into(),
        SyncState::Attention(r) => crate::localized_format!("需要处理：{}", "Needs attention: {}", reason_text(r)),
    }
}

/// The line under a folder: where on Feishu, its state, conflicts waiting.
fn conn_desc(c: &Conn) -> String {
    let mut parts = vec![];
    if c.place.is_empty() && c.docs > 0 { parts.push(crate::localized_count!(c.docs, "{} 篇单独链接的文档", "{} linked page", "{} linked pages", c.docs)) }
    parts.push(state_line(c));
    if c.conflicts > 0 { parts.push(crate::localized_count!(c.conflicts, "{} 篇有冲突待处理", "{} page to sort out", "{} pages to sort out", c.conflicts)) }
    parts.join(" · ")
}

// ------------------------------------------------------------ the dialogs' state

/// What the Workspace holds for Feishu: the dialog open, if any.
#[derive(Default)]
pub struct State {
    pub add: Option<AddSync>,
    pub link: Option<LinkDoc>,
    pub own: Option<OwnApp>,
}

/// 添加同步…: a local folder (or a new one) on the left, a place on Feishu on the right, then what will happen.
pub struct AddSync {
    /// The top-level folder; None: a new one, named in `name`.
    pub key: Option<String>,
    pub name: Entity<TextField>,
    /// 0: a wiki; 1: My Space.
    pub tab: usize,
    pub spaces: Option<Result<Vec<(String, String)>, String>>,
    /// Children by what they're under (`tree_key`); None while asked for.
    pub kids: HashMap<String, Option<Result<Vec<Node>, String>>>,
    pub open: HashSet<String>,
    pub picked: Option<Target>,
    pub search: Entity<TextField>,
    /// The second step: (documents on Feishu, documents here).
    pub preview: Option<(Option<Result<usize, String>>, Option<usize>)>,
}

/// 从飞书链接新建: the link pasted, into `parent` (as 新建 takes it).
pub struct LinkDoc { pub parent: Option<String>, pub url: Entity<TextField>, pub busy: bool, pub error: Option<String> }

/// 使用自己的飞书应用: its id and secret.
pub struct OwnApp { pub id: Entity<TextField>, pub secret: Entity<TextField> }

fn tree_key(t: &Target) -> String { match t { Target::Wiki { space, node, .. } => format!("w:{space}:{node}"), Target::Folder { token, .. } => format!("f:{token}") } }

/// A control harness scripts click by name (`anchor <name>`).
fn probe<E: ParentElement + Styled>(e: E, name: impl Into<SharedString>) -> E { e.relative().children(crate::devtools::anchor_probe(name)) }

fn field(placeholder: &str, cx: &mut App) -> Entity<TextField> { cx.new(|cx| { let mut f = TextField::new(placeholder, cx); f.size = 14.; f }) }

// ------------------------------------------------------------ Settings › Sync › 飞书

impl Workspace {
    /// The Feishu section at the end of Settings › Sync.
    pub(crate) fn feishu_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !Feishu::available(cx) { return None }
        let v = Feishu::view(cx).clone();
        let g = geo();
        let mut col = div().w_full().flex().flex_col().gap(px(g.section_gap));
        if let Some(c) = &v.connecting {
            col = col.child(self.feishu_connecting(c, cx));
        } else if let Some(acct) = &v.account {
            col = col.child(self.feishu_account(&v, acct, cx));
            col = col.child(self.feishu_list(&v, cx)).child(self.feishu_footer(cx));
        } else {
            col = col.child(self.feishu_signed_out(&v, cx));
        }
        // captioned like the page's other groups (`settings::group`)
        Some(div().w_full().flex().flex_col().gap(px(g.label_gap)).child(crate::settings::caption(tr("飞书", "Feishu"))).child(col).into_any_element())
    }

    fn feishu_signed_out(&self, v: &View, cx: &mut Context<Self>) -> Card {
        let g = geo();
        let lark = v.lark;
        Card::new("feishu-intro").w_full().px(px(g.item_px)).py(px(g.item_py + 4.)).gap(px(12.))
            .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
                .child(crate::ui::ui_para(SharedString::from(tr("在 Quiet 和飞书之间同步文档：一个文件夹对应飞书知识库或「我的空间」里的一个位置，两边都能写。", "Sync documents between Quiet and Feishu: a folder pairs with a place in a Feishu wiki or in My Space, and you can write on either side.")))))
            .children(v.error.clone().map(|e| Notice::new(crate::localized_format!("没能连接：{}", "Couldn’t connect: {}", e))))
            .child(div().flex().flex_wrap().items_center().gap(px(12.))
                .child(probe(Button::primary("feishu-connect").label(tr("连接飞书", "Connect Feishu")).disabled(!v.ready).on_click(cx.listener(|_, _, _, cx| Feishu::connect(cx))), "feishu-connect"))
                .child(div().id("feishu-lark").flex().items_center().gap(px(6.)).cursor_control()
                    .on_click(cx.listener(move |_, _, _, cx| Feishu::set_lark(!lark, cx)))
                    .child(Switch::new(lark))
                    .child(div().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).child(tr("Lark（国际版）", "Lark (international)"))))
                .child(div().flex_1())
                .child(Button::link("feishu-own").sized(ButtonSize::Sm).label(tr("使用自己的飞书应用…", "Use your own Feishu app…")).on_click(cx.listener(|w, _, window, cx| w.open_feishu_own(window, cx)))))
    }

    fn feishu_connecting(&self, c: &super::Connecting, cx: &mut Context<Self>) -> Card {
        let g = geo();
        let (title, text) = match c.step {
            0 => (tr("请在浏览器中完成授权", "Finish in your browser"), tr("授权完成后回到这里，会自动继续。", "Come back here when you’re done; Quiet carries on by itself.")),
            1 => (tr("第一步：在飞书里创建 Quiet 的应用", "Step 1: set Quiet up in your Feishu"), tr("用飞书扫码，或在浏览器中打开，按提示确认。只需要做一次。", "Scan with Feishu, or open it in your browser, and confirm. You only do this once.")),
            _ => (tr("第二步：允许 Quiet 读写你的文档", "Step 2: let Quiet read and write your documents"), tr("用飞书扫码，或在浏览器中打开，确认授权。", "Scan with Feishu, or open it in your browser, and allow it.")),
        };
        let url = c.url.clone();
        let open = url.clone();
        Card::new("feishu-connecting").w_full().items_center().px(px(32.)).py(px(28.)).gap(px(12.))
            .child(if url.is_empty() || c.step == 0 { Spinner::new(22.).id("feishu-wait").color(color::foreground()).into_any_element() } else { crate::cloud::ui::own::qr(&url, 4.).into_any_element() })
            .child(div().pt(px(4.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(title))
            .child(div().max_w(px(420.)).text_center().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_para(SharedString::from(text))))
            .child(div().pt(px(4.)).flex().gap(px(8.))
                .when(!url.is_empty(), |d| d.child(Button::outline("feishu-open-browser").icon("ft-link").label(tr("在浏览器中打开", "Open in Browser")).on_click(move |_, _, cx| cx.open_url(&open))))
                .child(probe(Button::ghost("feishu-cancel").sized(ButtonSize::Default).label(tr("取消", "Cancel")).on_click(cx.listener(|_, _, _, cx| Feishu::cancel_connect(cx))), "feishu-cancel")))
    }

    fn feishu_account(&self, v: &View, a: &fdl_core::remote::feishu::Link, cx: &mut Context<Self>) -> Card {
        let g = geo();
        let brand = match a.brand { fdl_core::remote::feishu::Brand::Lark => "Lark", _ => tr("飞书", "Feishu") };
        let who = if a.user_name.is_empty() { brand.to_string() } else { a.user_name.clone() };
        let card = Card::new("feishu-account").w_full()
            .child(div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(12.))
                .child(Avatar::new(&who).picture(v.avatar.clone()).sized(36.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(g.text)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(who))
                    .child(div().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).child(crate::localized_format!("已连接{}", "Connected to {}", brand)))));
        if v.rescope && !v.expired {
            return card.child(div().w_full().px(px(g.item_px)).pb(px(g.item_py)).child(Notice::new(tr("重新授权后，数据表也会同步到飞书多维表格。文档照常同步。", "Allow Quiet again to sync data tables as Feishu bases too. Documents keep syncing.")).plain()
                .action(Button::primary("feishu-rescope").sized(ButtonSize::Sm).label(tr("重新授权", "Allow Again")).on_click(cx.listener(|_, _, _, cx| Feishu::connect(cx))))))
        }
        if !v.expired { return card }
        card.child(div().w_full().px(px(g.item_px)).pb(px(g.item_py)).child(Notice::new(tr("需要处理：重新连接飞书。这期间的修改都留在本机，连上后会同步。", "Needs attention: connect Feishu again. Edits made meanwhile stay here and sync once it’s back.")).plain()
            .action(Button::primary("feishu-reconnect").sized(ButtonSize::Sm).label(tr("重新连接飞书", "Connect Feishu Again")).on_click(cx.listener(|_, _, _, cx| Feishu::connect(cx))))))
    }

    /// 同步列表: each folder ⇄ its place, its state and ⋯; then 添加同步….
    fn feishu_list(&self, v: &View, cx: &mut Context<Self>) -> Div {
        let mut rows: Vec<AnyElement> = v.connections.iter().map(|c| self.feishu_row(c, cx)).collect();
        if rows.is_empty() { rows.push(div().px(px(geo().item_px)).py(px(geo().item_py)).text_size(px(geo().text)).text_color(color::muted_foreground()).child(tr("还没有文件夹和飞书同步。", "No folder syncs with Feishu yet.")).into_any_element()) }
        rows.push(div().w_full().px(px(geo().item_px)).py(px(geo().item_py)).flex()
            .child(probe(Button::outline("feishu-add").sized(ButtonSize::Sm).icon("plus").label(tr("添加同步…", "Add Sync…")).on_click(cx.listener(|w, _, window, cx| w.open_feishu_add(None, window, cx))), "feishu-add"))
            .into_any_element());
        group("feishu-list", Some(tr("与飞书同步的文件夹", "Folders syncing with Feishu")), rows)
    }

    fn feishu_row(&self, c: &Conn, cx: &mut Context<Self>) -> AnyElement {
        let key = c.key.clone();
        let (url, paused) = (c.url.clone(), c.paused);
        let labels = vec![tr("在飞书中打开", "Open in Feishu"), tr("立即同步", "Sync Now"), if paused { tr("继续同步", "Resume") } else { tr("暂停", "Pause") }, tr("断开", "Disconnect")];
        let menu = self.action_menu(SharedString::from(format!("feishu-more-{key}")), labels, Some(3), move |_, i, cx| match i {
            0 => if !url.is_empty() { cx.open_url(&url) },
            1 => Feishu::sync_now(Some(&key), cx),
            2 => Feishu::pause(&key, !paused, cx),
            _ => Feishu::unlink(&key, cx),
        }, cx);
        let lead = match (&c.state, c.paused) {
            (_, true) => None,
            (SyncState::Syncing { .. }, _) => Some(Spinner::new(12.).id(SharedString::from(format!("feishu-spin-{}", c.key))).into_any_element()),
            (SyncState::Attention(_), _) => Some(StatusDot::new().size(px(7.)).into_any_element()),
            _ => None,
        };
        let fix = match &c.state {
            SyncState::Attention(Reason::SignIn) => Some(Button::outline(SharedString::from(format!("feishu-fix-{}", c.key))).sized(ButtonSize::Sm).label(tr("重新连接", "Reconnect")).on_click(cx.listener(|_, _, _, cx| Feishu::connect(cx))).into_any_element()),
            SyncState::Attention(_) | SyncState::Offline => { let k = c.key.clone(); Some(Button::outline(SharedString::from(format!("feishu-retry-{}", c.key))).sized(ButtonSize::Sm).label(tr("再试一次", "Try Again")).on_click(cx.listener(move |_, _, _, cx| Feishu::sync_now(Some(&k), cx))).into_any_element()) }
            _ => None,
        };
        let items = match &c.state { SyncState::Attention(Reason::Unsyncable { items }) => items.clone(), _ => vec![] };
        let g = geo();
        div().w_full().flex().flex_col()
            .child(Item::new(format!("{}  ⇄  {}", c.name, if c.place.is_empty() { tr("飞书", "Feishu").to_string() } else { c.place.clone() })).description(Some(conn_desc(c)))
                .child(div().flex().items_center().gap(px(8.)).children(lead).children(fix).child(menu)))
            .when(!items.is_empty(), |d| d.child(div().px(px(g.item_px)).pb(px(g.item_py)).flex().flex_col().gap(px(2.))
                .children(items.into_iter().take(8).map(|t| div().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).child(t)))))
            .into_any_element()
    }

    fn feishu_footer(&self, cx: &mut Context<Self>) -> Div {
        let row = |title: &str, desc: &str, control: Button| div().w_full().child(Item::new(title.to_string()).description(Some(desc.to_string())).child(control)).into_any_element();
        group("feishu-footer", None, vec![
            row(tr("使用自己的飞书应用", "Use your own Feishu app"), tr("高级：用你在飞书开放平台创建的应用连接。", "Advanced: connect through an app you made on the Feishu Open Platform."),
                Button::outline("feishu-own-2").sized(ButtonSize::Sm).label(tr("设置…", "Set Up…")).on_click(cx.listener(|w, _, window, cx| w.open_feishu_own(window, cx)))),
            row(tr("断开飞书", "Disconnect Feishu"), tr("各文件夹停止同步，本机和飞书上的文档都保留。", "Every folder stops syncing; the documents here and on Feishu stay."),
                probe(Button::destructive("feishu-disconnect").sized(ButtonSize::Sm).label(tr("断开飞书", "Disconnect")).on_click(cx.listener(|_, _, _, cx| Feishu::disconnect(cx))), "feishu-disconnect")),
        ])
    }
}

// ------------------------------------------------------------ the dialogs

impl Workspace {
    /// 添加同步… (`key`: from a folder's ⋯ 与飞书同步…, that folder picked).
    pub(crate) fn open_feishu_add(&mut self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if Feishu::view(cx).account.is_none() {
            self.open_settings(crate::settings::Page::Sync, cx);
            self.show_toast(tr("先连接飞书，再添加同步。", "Connect Feishu first, then add a sync."), cx);
            return
        }
        let name = field(tr("新文件夹的名字", "New folder name"), cx);
        let search = field(tr("搜索", "Search"), cx);
        cx.subscribe_in(&search, window, |_, _, ev: &TextFieldEvent, _, cx| if matches!(ev, TextFieldEvent::Changed) { cx.notify() }).detach();
        let key = key.or_else(|| self.store.top_folders().into_iter().find(|t| Feishu::view(cx).conn(&t.0).is_none()).map(|t| t.0));
        self.feishu.add = Some(AddSync { key, name, tab: 0, spaces: None, kids: HashMap::new(), open: HashSet::new(), picked: None, search, preview: None });
        let task = Feishu::spaces(cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| { if let Some(a) = &mut w.feishu.add { a.spaces = Some(r) } cx.notify() });
        }).detach();
        cx.notify();
    }

    fn feishu_expand(&mut self, t: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &mut self.feishu.add else { return };
        let k = tree_key(&t);
        if !a.open.insert(k.clone()) { a.open.remove(&k); cx.notify(); return }
        if a.kids.contains_key(&k) { cx.notify(); return }
        a.kids.insert(k.clone(), None);
        let task = Feishu::children(&t, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| { if let Some(a) = &mut w.feishu.add { a.kids.insert(k, Some(r)); } cx.notify() });
        }).detach();
        cx.notify();
    }

    fn feishu_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &mut self.feishu.add else { return };
        let Some(t) = a.picked.clone() else { return };
        a.preview = Some((None, None));
        let down = Feishu::count(&t, cx);
        let dir = a.key.as_ref().and_then(|k| self.store.top_keys_dirs().into_iter().find(|(x, _)| x == k).map(|(_, d)| d));
        cx.spawn_in(window, async move |this, cx| {
            let n = down.await;
            let _ = this.update(cx, |w, cx| { if let Some((d, _)) = w.feishu.add.as_mut().and_then(|a| a.preview.as_mut()) { *d = Some(n) } cx.notify() });
        }).detach();
        #[cfg(not(target_family = "wasm"))]
        {
            let up = cx.background_spawn(async move { dir.map(|d| super::runtime::local_docs(&d)).unwrap_or(0) });
            cx.spawn_in(window, async move |this, cx| {
                let l = up.await;
                let _ = this.update(cx, |w, cx| { if let Some((_, u)) = w.feishu.add.as_mut().and_then(|a| a.preview.as_mut()) { *u = Some(l) } cx.notify() });
            }).detach();
        }
        #[cfg(target_family = "wasm")]
        let _ = dir;
        cx.notify();
    }

    /// 开始同步: a new folder made first when asked for, then the sync added.
    fn feishu_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.feishu.add.take() else { return };
        let Some(t) = a.picked else { return };
        let key = match a.key {
            Some(k) => k,
            None => {
                let name = a.name.read(cx).text.trim().to_string();
                let name = if name.is_empty() { t.path().rsplit(" / ").next().unwrap_or("Feishu").to_string() } else { name };
                match self.feishu_new_folder(&name) { Ok(k) => k, Err(e) => { self.show_toast(&e, cx); return } }
            }
        };
        Feishu::add_sync(&key, t, cx);
        cx.notify();
    }

    /// A new top-level folder beside the first one (in 文稿, as a rule).
    fn feishu_new_folder(&mut self, name: &str) -> Result<String, String> {
        let clean: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c }).collect();
        let base = self.store.top_keys_dirs().into_iter().next().and_then(|(_, d)| d.parent().map(|p| p.to_path_buf())).ok_or_else(|| tr("没有地方新建文件夹", "There’s nowhere to make the folder").to_string())?;
        let dir = base.join(clean.trim());
        if dir.exists() && std::fs::read_dir(&dir).map(|mut r| r.next().is_some()).unwrap_or(true) { return Err(tr("已经有同名的文件夹了，换一个名字吧。", "There’s a folder by that name already; pick another name.").into()) }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        self.store.add_folder(&dir).map_err(|e| format!("{e:?}"))
    }

    pub(crate) fn render_feishu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(a) = &self.feishu.add { return Some(self.render_feishu_add(a, window, cx)) }
        if let Some(l) = &self.feishu.link { return Some(self.render_feishu_link(l, window, cx)) }
        if let Some(o) = &self.feishu.own { return Some(self.render_feishu_own(o, window, cx)) }
        None
    }

    fn dialog_w(window: &Window, w: f32) -> Pixels { let vw = f32::from(window.viewport_size().width); px(if crate::theme::compact(vw) { (vw - 32.).min(w) } else { w }) }

    fn render_feishu_add(&self, a: &AddSync, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let g = geo();
        let close = cx.listener(|w, _, _, cx| { w.feishu.add = None; cx.notify() });
        let dialog = Dialog::new("feishu-add").w(Self::dialog_w(window, 640.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(close)
            .title(tr("添加同步", "Add Sync"));
        // Step two: what will happen.
        if let Some((down, up)) = &a.preview {
            let name = match &a.key { Some(k) => self.store.top_folders().into_iter().find(|t| &t.0 == k).map(|t| t.1).unwrap_or_default(), None => a.name.read(cx).text.trim().to_string() };
            let place = a.picked.as_ref().map(|t| t.path().to_string()).unwrap_or_default();
            let line = |t: String| div().flex().items_center().gap(px(8.)).text_size(px(g.text)).text_color(color::foreground()).child(div().size(px(5.)).rounded_full().bg(color::muted_foreground())).child(t);
            let waiting = || div().flex().items_center().gap(px(8.)).child(Spinner::new(14.).id("feishu-preview-wait")).child(div().text_size(px(g.text)).text_color(color::muted_foreground()).child(tr("正在清点…", "Counting…")));
            let mut body = div().w_full().flex().flex_col().gap(px(10.));
            body = body.child(match down {
                None => waiting(),
                Some(Ok(n)) => line(crate::localized_count!(*n, "将下载 {} 篇文档", "{} document will come down", "{} documents will come down", n)),
                Some(Err(e)) => line(e.clone()),
            });
            body = match up {
                None => body.child(waiting()),
                Some(n) => body.child(line(crate::localized_count!(*n, "将上传 {} 篇", "{} will go up", "{} will go up", n)))
                    .child(line(tr("只有文档会同步到飞书", "Only documents sync to Feishu").into())),
            };
            let ready = matches!(down, Some(Ok(_))) && up.is_some();
            return crate::design::scrim().child(dialog
                .description(crate::localized_format!("「{}」⇄ 飞书「{}」", "“{}” ⇄ Feishu “{}”", name, place))
                .child(body)
                .footer(div().w_full().flex().items_center().gap(px(8.))
                    .child(Button::ghost("feishu-add-back").sized(ButtonSize::Default).label(tr("上一步", "Back")).on_click(cx.listener(|w, _, _, cx| { if let Some(a) = &mut w.feishu.add { a.preview = None } cx.notify() })))
                    .child(div().flex_1())
                    .child(Button::outline("feishu-add-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.feishu.add = None; cx.notify() })))
                    .child(probe(Button::primary("feishu-add-go").label(tr("开始同步", "Start Syncing")).disabled(!ready).on_click(cx.listener(|w, _, _, cx| w.feishu_confirm(cx))), "feishu-add-go")))).into_any_element();
        }
        // Step one: left the folder here, right the place on Feishu.
        let view = Feishu::view(cx).clone();
        let mut left = div().w(px(200.)).flex_none().flex().flex_col().gap(px(2.))
            .child(div().pb(px(4.)).text_size(px(g.text - 1.)).font_weight(FontWeight::MEDIUM).text_color(color::muted_foreground()).child(tr("本地文件夹", "Folder here")));
        for (k, name, _, _) in self.store.top_folders() {
            let taken = view.conn(&k).is_some_and(|c| !c.place.is_empty());
            let on = a.key.as_deref() == Some(k.as_str());
            let kk = k.clone();
            left = left.child(pick_row(SharedString::from(format!("feishu-local-{k}")), "folder", name, on, taken)
                .when(!taken, |d| d.on_click(cx.listener(move |w, _, _, cx| { if let Some(a) = &mut w.feishu.add { a.key = Some(kk.clone()) } cx.notify() }))));
        }
        let new_on = a.key.is_none();
        left = left.child(pick_row("feishu-local-new".into(), "plus", tr("新建文件夹", "New folder").into(), new_on, false)
            .on_click(cx.listener(|w, _, window, cx| { if let Some(a) = &mut w.feishu.add { a.key = None; let h = a.name.focus_handle(cx); window.focus(&h, cx); } cx.notify() })));
        if new_on {
            left = left.child(Field::new("feishu-new-name").focused(a.name.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(a.name.clone())));
        }
        let tabs = Segmented::new().named("feishu-tabs")
            .child(Segment::new(("feishu-tab", 0usize), tr("知识库", "Wiki")).selected(a.tab == 0).on_click(cx.listener(|w, _, _, cx| { if let Some(a) = &mut w.feishu.add { a.tab = 0 } cx.notify() })))
            .child(Segment::new(("feishu-tab", 1usize), tr("我的空间", "My Space")).selected(a.tab == 1).on_click(cx.listener(|w, _, _, cx| { if let Some(a) = &mut w.feishu.add { a.tab = 1 } cx.notify() })));
        let query = a.search.read(cx).text.trim().to_lowercase();
        let mut rows: Vec<AnyElement> = vec![];
        if a.tab == 0 {
            match &a.spaces {
                None => rows.push(Spinner::new(14.).id("feishu-spaces-wait").into_any_element()),
                Some(Err(e)) => rows.push(Notice::new(e.clone()).plain().into_any_element()),
                Some(Ok(spaces)) if spaces.is_empty() => rows.push(div().text_size(px(g.text)).text_color(color::muted_foreground()).child(tr("这个账号还没有能编辑的知识库。", "This account has no wiki it can edit yet.")).into_any_element()),
                Some(Ok(spaces)) => for (id, name) in spaces {
                    let t = Target::Wiki { space: id.clone(), node: String::new(), path: name.clone(), url: String::new() };
                    self.feishu_tree_rows(a, t, name.clone(), true, 0, &query, &mut rows, cx);
                },
            }
        } else {
            let t = Target::Folder { token: String::new(), path: tr("我的空间", "My Space").into(), url: String::new() };
            self.feishu_tree_rows(a, t, tr("我的空间", "My Space").into(), true, 0, &query, &mut rows, cx);
        }
        let right = div().flex_1().min_w_0().flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(8.)).child(tabs).child(Field::new("feishu-search").flex_1().focused(a.search.read(cx).is_focused(window)).child(icon("search", 14., color::muted_foreground())).child(div().flex_1().min_w_0().child(a.search.clone()))))
            .child(div().id("feishu-tree").h(px(300.)).overflow_y_scroll().flex().flex_col().gap(px(1.)).children(rows));
        let ok = a.picked.is_some() && (a.key.is_some() || !a.name.read(cx).text.trim().is_empty());
        crate::design::scrim().child(dialog
            .description(tr("选一个本地文件夹和飞书上的位置，两边的文档会保持一致。", "Pick a folder here and a place on Feishu; the documents on both sides stay the same."))
            .child(div().w_full().flex().gap(px(16.)).child(left).child(right))
            .footer(div().w_full().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).overflow_hidden().whitespace_nowrap().text_ellipsis().children(a.picked.as_ref().map(|t| crate::localized_format!("飞书位置：{}", "On Feishu: {}", t.path()))))
                .child(Button::outline("feishu-add-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.feishu.add = None; cx.notify() })))
                .child(probe(Button::primary("feishu-add-next").label(tr("下一步", "Next")).disabled(!ok).on_click(cx.listener(|w, _, window, cx| w.feishu_next(window, cx))), "feishu-add-next"))))
            .into_any_element()
    }

    /// One place and, opened, what is under it; with a search typed, only what matches (of what has been opened).
    #[allow(clippy::too_many_arguments)]
    fn feishu_tree_rows(&self, a: &AddSync, t: Target, title: String, has_child: bool, depth: usize, query: &str, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let k = tree_key(&t);
        let open = a.open.contains(&k) || !query.is_empty();
        let shown = query.is_empty() || title.to_lowercase().contains(query);
        if shown {
            let on = a.picked.as_ref().is_some_and(|p| tree_key(p) == k && p.path() == t.path());
            let (pick, exp) = (t.clone(), t.clone());
            let g = geo();
            out.push(div().id(SharedString::from(format!("feishu-node-{k}"))).relative().children(crate::devtools::anchor_probe(format!("feishu-node:{title}"))).h(px(30.)).pl(px(4. + 16. * if query.is_empty() { depth as f32 } else { 0. })).pr(px(8.)).flex().items_center().gap(px(4.))
                .rounded(px(crate::design::R - 2.)).cursor_control()
                .when(on, |d| d.bg(color::accent())).when(!on, |d| d.hover(|s| s.bg(color::accent())))
                .on_click(cx.listener(move |w, _, _, cx| { if let Some(a) = &mut w.feishu.add { a.picked = Some(pick.clone()) } cx.notify() }))
                .child(div().id(SharedString::from(format!("feishu-exp-{k}"))).size(px(18.)).flex_none().flex().items_center().justify_center().rounded(px(4.))
                    .when(has_child && query.is_empty(), |d| d.cursor_control().hover(|s| s.bg(color::muted()))
                        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., color::muted_foreground()))
                        .on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.feishu_expand(exp.clone(), window, cx) }))))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(g.text)).text_color(color::foreground()).child(if query.is_empty() { title.clone() } else { t.path().to_string() }))
                .into_any_element());
        }
        if !open { return }
        match a.kids.get(&k) {
            Some(Some(Ok(kids))) => for n in kids {
                if a.tab == 1 && !n.folder { continue }
                let path = format!("{} / {}", t.path(), n.title);
                let child = match &t {
                    Target::Wiki { space, .. } => Target::Wiki { space: space.clone(), node: n.token.clone(), path, url: n.url.clone() },
                    Target::Folder { .. } => Target::Folder { token: n.token.clone(), path, url: n.url.clone() },
                };
                self.feishu_tree_rows(a, child, n.title.clone(), n.has_child, depth + 1, query, out, cx);
            },
            Some(Some(Err(e))) if query.is_empty() => out.push(div().pl(px(24. + 16. * depth as f32)).text_size(px(geo().text - 1.)).text_color(color::destructive()).child(e.clone()).into_any_element()),
            Some(None) if query.is_empty() => out.push(div().pl(px(24. + 16. * depth as f32)).h(px(26.)).flex().items_center().child(Spinner::new(12.).id(SharedString::from(format!("feishu-wait-{k}")))).into_any_element()),
            _ => {}
        }
    }

    /// 从飞书链接新建 (the new menu): into `parent`, as 新建文档 would.
    pub(crate) fn open_feishu_link(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if Feishu::view(cx).account.is_none() {
            self.open_settings(crate::settings::Page::Sync, cx);
            self.show_toast(tr("先连接飞书，再从链接新建。", "Connect Feishu first, then make a page from a link."), cx);
            return
        }
        let url = field("https://….feishu.cn/wiki/…", cx);
        cx.subscribe_in(&url, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => w.feishu_link_go(window, cx),
            TextFieldEvent::Cancel => { w.feishu.link = None; cx.notify() }
            _ => {}
        }).detach();
        let h = url.focus_handle(cx);
        window.focus(&h, cx);
        self.feishu.link = Some(LinkDoc { parent, url, busy: false, error: None });
        cx.notify();
    }

    fn feishu_link_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = &mut self.feishu.link else { return };
        if l.busy { return }
        let url = l.url.read(cx).text.trim().to_string();
        if !url.starts_with("http") { l.error = Some(tr("请粘贴一个飞书文档的链接。", "Paste a link to a Feishu document.").into()); cx.notify(); return }
        l.busy = true;
        l.error = None;
        let task = Feishu::resolve_link(&url, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                match r {
                    Ok((link, title)) => w.feishu_link_made(link, title, window, cx),
                    Err(e) => if let Some(l) = &mut w.feishu.link { l.busy = false; l.error = Some(e) },
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// The linked page made empty (its first sync fills it) and opened.
    fn feishu_link_made(&mut self, link: fdl_core::remote::feishu::state::PageLink, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.feishu.link.take() else { return };
        let title = if title.is_empty() { tr("飞书文档", "Feishu document").to_string() } else { title };
        let doc = crate::model::Document { title: crate::model::RichText::plain(&title), ..Default::default() };
        let made = self.store.create_from_in(&doc, l.parent.as_deref()).and_then(|id| { self.store.update_meta(&id, |m| m.feishu = Some(link))?; Ok(id) });
        match made {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort();
                self.reveal_in_tree(&id);
                self.open(&id, window, cx);
                Feishu::linked(cx);
            }
            Err(e) => self.show_toast(&crate::localized_format!("新建失败：{}", "Could not create document: {}", e), cx),
        }
    }

    fn render_feishu_link(&self, l: &LinkDoc, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = l.busy;
        crate::design::scrim().child(Dialog::new("feishu-link").w(Self::dialog_w(window, 440.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, _, cx| { w.feishu.link = None; cx.notify() }))
            .title(tr("从飞书链接新建", "New from Feishu Link"))
            .description(tr("粘贴一篇飞书文档的链接，它会下载到这里，之后两边保持同步。", "Paste a link to a Feishu document. It comes down here and stays in sync from then on."))
            .child(div().w_full().flex().flex_col().gap(px(8.))
                .child(Field::new("feishu-link-url").focused(l.url.read(cx).is_focused(window)).invalid(l.error.is_some()).child(div().flex_1().min_w_0().child(l.url.clone())))
                .children(l.error.clone().map(|e| div().text_size(px(13.)).text_color(color::destructive()).child(e))))
            .footer(div().w_full().flex().items_center().gap(px(8.)).child(div().flex_1()).children(busy.then(|| Spinner::new(16.).id("feishu-link-busy")))
                .child(Button::outline("feishu-link-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.feishu.link = None; cx.notify() })))
                .child(probe(Button::primary("feishu-link-go").label(tr("新建", "Create")).disabled(busy).on_click(cx.listener(|w, _, window, cx| w.feishu_link_go(window, cx))), "feishu-link-go"))))
            .into_any_element()
    }

    fn open_feishu_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = field("cli_…", cx);
        let secret = field(tr("应用密钥", "App secret"), cx);
        let h = id.focus_handle(cx);
        window.focus(&h, cx);
        self.feishu.own = Some(OwnApp { id, secret });
        cx.notify();
    }

    fn render_feishu_own(&self, o: &OwnApp, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let g = geo();
        let ok = !o.id.read(cx).text.trim().is_empty() && !o.secret.read(cx).text.trim().is_empty();
        let label = |t: &str| div().text_size(px(g.text - 1.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(t.to_string());
        crate::design::scrim().child(Dialog::new("feishu-own").w(Self::dialog_w(window, 460.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, _, cx| { w.feishu.own = None; cx.notify() }))
            .title(tr("使用自己的飞书应用", "Use Your Own Feishu App"))
            .description(crate::localized_format!("在飞书开放平台创建企业自建应用，开通文档和知识库权限，重定向地址填 {}，再把应用的 ID 和密钥填在这里。", "Make a custom app on the Feishu Open Platform, turn on the docs and wiki permissions, set the redirect address to {}, then enter the app’s ID and secret here.", redirect()))
            .child(div().w_full().flex().flex_col().gap(px(6.))
                .child(label("App ID")).child(Field::new("feishu-own-id").focused(o.id.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(o.id.clone())))
                .child(div().h(px(4.))).child(label("App Secret")).child(Field::new("feishu-own-secret").focused(o.secret.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(o.secret.clone()))))
            .footer(div().w_full().flex().items_center().gap(px(8.)).child(div().flex_1())
                .child(Button::outline("feishu-own-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.feishu.own = None; cx.notify() })))
                .child(Button::primary("feishu-own-go").label(tr("连接", "Connect")).disabled(!ok).on_click(cx.listener(|w, _, _, cx| {
                    let Some(o) = w.feishu.own.take() else { return };
                    let (id, secret) = (o.id.read(cx).text.trim().to_string(), o.secret.read(cx).text.trim().to_string());
                    w.open_settings(crate::settings::Page::Sync, cx);
                    Feishu::connect_own(id, secret, cx);
                    cx.notify();
                })))))
            .into_any_element()
    }
}

/// Where route C's sign-in comes back to, for the person to enter in their app's settings.
fn redirect() -> String {
    #[cfg(not(target_family = "wasm"))]
    return format!("http://127.0.0.1:{}/callback", fdl_core::remote::feishu::auth::PORT);
    #[cfg(target_family = "wasm")]
    String::new()
}

/// A row of the dialog's left side: a glyph, a name, picked or not; `off`: syncing already.
fn pick_row(id: SharedString, glyph: &str, name: String, on: bool, off: bool) -> Stateful<Div> {
    let g = geo();
    div().id(id).relative().children(crate::devtools::anchor_probe(format!("feishu-local:{name}"))).h(px(30.)).px(px(8.)).flex().items_center().gap(px(8.)).rounded(px(crate::design::R - 2.))
        .when(on, |d| d.bg(color::accent())).when(!on && !off, |d| d.cursor_control().hover(|s| s.bg(color::accent()))).when(off, |d| d.opacity(0.5))
        .child(icon(glyph, 14., color::muted_foreground()))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(g.text)).text_color(color::foreground()).child(name))
}

// ------------------------------------------------------------ the sidebar, documents

/// After a top-level folder's name in the sidebar: where its Feishu sync stands.
pub fn sidebar_mark(key: &str, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let c = Feishu::view(cx).conn(key)?.clone();
    let id = SharedString::from(format!("feishu-mark-{key}"));
    let line = match &c.state {
        SyncState::Synced { at } if !c.paused && c.conflicts == 0 => crate::localized_format!("已与飞书同步 · {}", "Synced with Feishu · {}", crate::cloud::ui::ago(*at)),
        _ => crate::localized_format!("飞书：{}", "Feishu: {}", conn_desc(&c)),
    };
    let slot = div().id(id.clone()).size(px(crate::cloud::ui::sidebar::SLOT)).flex_none().flex().items_center().justify_center();
    let attention = matches!(c.state, SyncState::Attention(_)) || c.conflicts > 0;
    Some(match &c.state {
        _ if attention => slot.rounded(px(5.)).cursor_control().hover(|s| s.bg(crate::theme::Theme::sidebar_hover())).child(StatusDot::new().size(px(7.))).tip(&line, None)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.open_settings(crate::settings::Page::Sync, cx); cx.notify() })).into_any_element(),
        SyncState::Syncing { wait: None, .. } if !c.paused => slot.child(Spinner::new(12.).id(SharedString::from(format!("{id}-spin")))).tip(&line, None).into_any_element(),
        SyncState::Offline => slot.child(icon("cloud-slash", 12., color::muted_foreground())).tip(&line, None).into_any_element(),
        _ => slot.child(icon("cloud", 12., color::muted_foreground())).tip(&line, None).into_any_element(),
    })
}

/// A Feishu-only block kept as it came (a sheet, a base, a mind map…): what it is and 在飞书中打开.
pub fn raw_card(block: u64, tag: &str, url: Option<String>) -> Option<AnyElement> {
    let name = match tag {
        "sheet" => tr("飞书电子表格", "Feishu sheet"),
        "bitable" | "base" => tr("飞书多维表格", "Feishu base"),
        "whiteboard" | "board" => tr("飞书画板", "Feishu whiteboard"),
        "mindnote" => tr("飞书思维笔记", "Feishu mind note"),
        "okr" => tr("飞书 OKR", "Feishu OKR"),
        "agenda" => tr("飞书议程", "Feishu agenda"),
        "iframe" => tr("飞书内嵌网页", "Feishu embed"),
        "chat_card" | "chat-card" => tr("飞书群名片", "Feishu group card"),
        "task" => tr("飞书任务", "Feishu task"),
        "poll" | "vote" => tr("飞书投票", "Feishu poll"),
        "link_preview" | "bookmark" => tr("飞书链接卡片", "Feishu link card"),
        "jira_issue" | "wiki_catalog" | "isv" | "add_ons" => tr("飞书小组件", "Feishu block"),
        _ => return None,
    };
    let g = geo();
    Some(div().w_full().px(px(12.)).py(px(10.)).rounded(px(crate::design::R)).border_1().border_color(color::border()).bg(color::card())
        .flex().items_center().gap(px(10.))
        .child(div().size(px(28.)).flex_none().rounded(px(6.)).bg(color::muted()).flex().items_center().justify_center().child(icon("cloud", 14., color::muted_foreground())))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(g.text)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(name))
            .child(div().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).child(tr("只能在飞书里查看和编辑，这里原样保留", "View and edit it on Feishu; it’s kept here as it is"))))
        .children(url.map(|u| Button::outline(SharedString::from(format!("feishu-raw-open-{block}"))).sized(ButtonSize::Sm).label(tr("在飞书中打开", "Open in Feishu")).on_click(move |_, _, cx| cx.open_url(&u))))
        .into_any_element())
}
