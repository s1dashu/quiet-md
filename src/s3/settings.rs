//! 设置 › 同步's 第三方存储 (docs/design/s3-sync.md §6): one way to sync beside the
//! account's — Apple, Google, an email account, or a bucket of one's own, which
//! needs no sign-in. The row sits in the same card; opened, the bucket's
//! settings under it. Which folders sync, and their 同步 / 取消同步 buttons, are
//! the page's own folder list, whatever backend keeps them.

use crate::app::Workspace;
use crate::design::{Button, ButtonSize, Field, FieldSize, color};
use crate::input::TextField;
use crate::s3::{self, S3};
use crate::settings::{group, row, tr};
use gpui::prelude::FluentBuilder;
use gpui::*;

fn input(id: &'static str, e: &Entity<TextField>) -> Field {
    // Wide enough for an endpoint or a bucket name beside the words (a phone stacks it, `RowControl for Field`).
    Field::new(id).sized(FieldSize::Sm).w(px(360.)).child(div().flex_1().min_w_0().child(e.clone()))
}

/// The way to sync without an account, as rows: folded, one that says what it
/// syncs with; open, its settings under it. In the sign-in card they are rows of
/// that card; signed in, [`section`] gives them a card of their own.
pub fn rows(cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let open = cx.default_global::<S3>().open;
    if open { s3::ensure_form(cx) }
    let saved = cx.global::<S3>().config.connections.first().cloned();
    let desc = match &saved {
        Some(c) => {
            let prefix = c.prefix();
            format!("{} · {} · {}", c.bucket, if prefix.is_empty() { "/".to_string() } else { prefix }, c.region)
        }
        None => tr("七牛、MinIO、Cloudflare R2、群晖…… 把笔记同步到你自己的桶里，不用登录。", "Qiniu, MinIO, Cloudflare R2, a NAS… sync your notes to a bucket of your own, no sign-in.").to_string(),
    };
    let toggle = Button::outline("s3-open").sized(ButtonSize::Sm)
        .label(if open { tr("收起", "Close") } else { tr("配置…", "Set Up…") })
        .on_click(cx.listener(|_, _, _, cx| s3::toggle_open(cx)));
    let mut out = vec![row(tr("S3 兼容存储", "S3-compatible storage"), Some(desc.into()), toggle).into_any_element()];
    if open { out.extend(form_rows(cx)) }
    out
}

/// The same rows as their own card, under the folder list (signed in).
pub fn section(cx: &mut Context<Workspace>) -> AnyElement {
    group("sync-third-party", Some(tr("另一种同步方式", "Another way to sync")), rows(cx)).into_any_element()
}

/// The Amazon S3 button, beside the sign-ins: chosen, it shows as selected and the
/// bucket is the way this computer syncs; another way chosen, it stops
/// ([`s3::set_active`]).
pub fn sign_in_button(cx: &mut Context<Workspace>) -> AnyElement {
    let active = cx.global::<S3>().config.active;
    Button::outline("sync-s3").label(tr("Amazon S3", "Amazon S3")).selected(active)
        .on_click(cx.listener(|_, _, _, cx| s3::choose(cx)))
        .into_any_element()
}

/// The bucket's settings, when its button opened them.
pub fn panel(cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !cx.default_global::<S3>().open { return None }
    s3::ensure_form(cx);
    Some(div().w_full().flex().flex_col().children(form_rows(cx)).into_any_element())
}

/// The bucket's settings, as the panels of the services people use ask for them.
fn form_rows(cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let g = crate::design::geo();
    let Some(f) = cx.global::<S3>().form.as_ref().map(|f| {
        (f.name.clone(), f.endpoint.clone(), f.access.clone(), f.secret.clone(), f.bucket.clone(),
         f.region.clone(), f.prefix.clone(), f.timeout.clone(), f.concurrency.clone(), f.path_style, f.verify)
    }) else { return vec![] };
    let (name, endpoint, access, secret, bucket, region, prefix, timeout, concurrency, path_style, verify) = f;
    let note_now = cx.global::<S3>().note.clone();
    let testing = cx.global::<S3>().testing;
    let toggle = |id: &'static str, label: &'static str, which: u8, cx: &mut Context<Workspace>| {
        Button::outline(id).sized(ButtonSize::Sm).label(label).on_click(cx.listener(move |_, _, _, cx| {
            let st = cx.default_global::<S3>();
            if let Some(f) = &mut st.form {
                if which == 0 { f.path_style = !f.path_style } else { f.verify = !f.verify }
            }
            cx.notify();
        }))
    };
    vec![
        row(tr("名称", "Name"), Some(tr("只在设置里显示", "Shown here only").into()), input("s3-name", &name)).into_any_element(),
        row("Endpoint", Some(tr("http:// 或 https://，可以带端口和路径前缀", "http:// or https://, a port and a path prefix allowed").into()), input("s3-endpoint", &endpoint)).into_any_element(),
        row("Access Key", None, input("s3-access", &access)).into_any_element(),
        row("Secret Key", Some(tr("存在这台电脑的钥匙串里", "Kept in this computer’s keychain").into()), input("s3-secret", &secret)).into_any_element(),
        row("Bucket", None, input("s3-bucket", &bucket)).into_any_element(),
        row("Region ID", None, input("s3-region", &region)).into_any_element(),
        row(tr("前缀", "Prefix"), Some(tr("桶内放这个库的路径，留空是根目录", "Where in the bucket the library lives; empty for the root").into()), input("s3-prefix", &prefix)).into_any_element(),
        row("Addressing", Some(tr("路径风格最适合自建服务与七牛", "Path-style suits self-hosted services and Qiniu").into()),
            toggle("s3-addr", if path_style { tr("路径（Path-style）", "Path-style") } else { tr("虚拟主机", "Virtual-hosted") }, 0, cx)).into_any_element(),
        row("TLS Verify", Some(tr("自签证书才需要跳过", "Skip only for a self-signed certificate").into()),
            toggle("s3-tls", if verify { tr("校验", "Verify") } else { tr("跳过", "Skip") }, 1, cx)).into_any_element(),
        row("Timeout (s)", None, input("s3-timeout", &timeout)).into_any_element(),
        row("Concurrent Reqs", Some(tr("同时进行的请求数，1–32", "Requests at once, 1–32").into()), input("s3-concurrency", &concurrency)).into_any_element(),
        row(tr("保存", "Save"), Some(tr("密钥进钥匙串；保存后，同步到桶里的文件夹立刻同步一次", "The secret goes to the keychain; folders on the bucket sync up at once").into()),
            div().flex().items_center().gap(px(8.))
                .child(Button::primary("s3-save").sized(ButtonSize::Sm).label(tr("保存", "Save")).on_click(cx.listener(|_, _, _, cx| s3::save_form(cx))))
                .child(Button::outline("s3-test").sized(ButtonSize::Sm).label(if testing { tr("正在测试…", "Testing…") } else { tr("测试连接", "Test Connection") }).on_click(cx.listener(|_, _, _, cx| s3::test_form(cx))))
                .when_some(note_now, |d, (ok, m)| d.child(div().max_w(px(240.)).text_color(if ok { color::muted_foreground() } else { color::destructive() }).child(crate::ui::ui_para(m))))).into_any_element(),
        row(tr("这个桶里的文件夹", "Folders on this bucket"), Some(tr("在下面的文件夹列表里用「同步」打开；「取消同步」停掉", "Turn one on with 同步 in the folder list below; 取消同步 stops it").into()),
            div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                .child(crate::ui::ui_para(bucket_line(cx)))).into_any_element(),
    ]
}

/// Which of this computer's folders the bucket keeps, and how each stands.
fn bucket_line(cx: &App) -> String {
    let linked: Vec<String> = cx.global::<S3>().status.iter().filter(|f| f.library.is_some()).map(|f| f.name.clone()).collect();
    if linked.is_empty() { return tr("还没有：在下面点一个文件夹的「同步」。", "None yet: press 同步 on a folder below.").to_string() }
    linked.join(tr("、", ", "))
}
