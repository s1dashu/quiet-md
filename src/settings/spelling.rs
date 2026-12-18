//! 设置 › 编辑 › 拼写和语法.
use crate::settings::view::SettingsView;
use crate::spelling::settings_ui::FIELDS;
use crate::design::{Button, ButtonSize, Field, FieldSize};
use crate::design::Input;
use crate::input::TextFieldEvent;
use crate::design::rows::{group, row, switch}; use crate::l10n::tr; use crate::prefs::prefs;
use gpui::{prelude::FluentBuilder, *};
use crate::spelling::settings_ui::unavailable;

impl SettingsView {
    fn spelling_field(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Input> {
        let me = cx.entity_id();
        if let Some(f) = FIELDS.with(|m| m.borrow().get(&me).map(|(f, _)| f.clone())) { return f }
        let f = cx.new(|cx| { let mut t = Input::new(tr("添加单词", "Add a word"), window, cx); t.placeholder_color = crate::theme::Theme::text_disabled(); t });
        let sub = cx.subscribe(&f, |w, _, ev: &TextFieldEvent, cx| match ev {
            TextFieldEvent::Submit => w.add_spelling_word(cx),
            TextFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        FIELDS.with(|m| m.borrow_mut().insert(me, (f.clone(), sub)));
        f
    }

    /// 添加: the field's word joins the dictionary.
    fn add_spelling_word(&mut self, cx: &mut Context<Self>) {
        let Some(f) = FIELDS.with(|m| m.borrow().get(&cx.entity_id()).map(|(f, _)| f.clone())) else { return };
        let word = f.read(cx).text.trim().to_string();
        if word.is_empty() { return }
        if word.contains(char::is_whitespace) {
            self.show_toast_kind(crate::ui::ToastKind::Error, tr("一次添加一个单词，不能有空格。", "Add one word at a time, without spaces."), cx);
            return;
        }
        match crate::spelling::learn(&word) {
            Ok(_) => f.update(cx, |f, cx| f.set_text("", cx)),
            Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}: {e}", tr("词典保存失败", "Saving the dictionary failed")), cx),
        }
        cx.refresh_windows();
    }

    fn remove_spelling_word(&mut self, word: &str, cx: &mut Context<Self>) {
        if let Err(e) = crate::spelling::unlearn(word) {
            self.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}: {e}", tr("词典保存失败", "Saving the dictionary failed")), cx);
        }
        cx.refresh_windows();
    }

    /// The 拼写和语法 group of 编辑.
    pub(crate) fn spelling_group(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = Some(tr("拼写和语法", "Spelling and grammar"));
        if !crate::spelling::available() {
            return group("group-spelling", title, vec![row(tr("拼写检查", "Spell checking"), Some(unavailable().into()), div()).into_any_element()]);
        }
        let p = prefs();
        let mut rows = vec![
            row(tr("输入时检查拼写", "Check spelling while typing"),
                // a phone has no right click: a long press opens the same menu (Editor::on_long_press)
                Some(if cfg!(mobile) { tr("拼错的单词下面画红色波浪线，长按选正确的拼写，或者学习、忽略它。中文、代码、链接、公式、标签和文件名不检查。", "Misspelled words get a red wavy underline; press and hold one to pick the right spelling, learn it or ignore it. Chinese, code, links, formulas, tags and file names aren’t checked.") }
                    else { tr("拼错的单词下面画红色波浪线，右键选正确的拼写，或者学习、忽略它。中文、代码、链接、公式、标签和文件名不检查。", "Misspelled words get a red wavy underline; right-click one to pick the right spelling, learn it or ignore it. Chinese, code, links, formulas, tags and file names aren’t checked.") }.into()),
                switch("pref-spell", p.spell_check).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.spell_check = !p.spell_check, cx)))).into_any_element(),
        ];
        if crate::spelling::grammar_available() && p.spell_check {
            rows.push(row(tr("检查语法", "Check grammar"), Some(tr("语法问题下面画绿色波浪线，右键查看说明和建议。", "Grammar issues get a green wavy underline; right-click one for what’s wrong and suggestions.").into()),
                switch("pref-grammar", p.grammar_check).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.grammar_check = !p.grammar_check, cx)))).into_any_element());
        }
        let choices = crate::spelling::language_choices();
        // one choice (Android: the system's spell checker settings pick it) is no choice
        if p.spell_check && choices.len() > 1 {
            let sel = choices.iter().position(|(v, _)| *v == p.spell_lang).unwrap_or(0);
            let values: Vec<String> = choices.iter().map(|(v, _)| v.clone()).collect();
            let auto = if crate::spelling::backend().is_some_and(|b| b.detects()) {
                tr("「自动识别」按系统的设置识别每段文字的语言；中英混排时只检查英文。", "Automatic follows the system’s detection for each paragraph; in mixed Chinese and English only the English is checked.")
            } else {
                tr("「自动识别」按每段文字判断语言；中英混排时只检查英文。", "Automatic tells each paragraph’s language; in mixed Chinese and English only the English is checked.")
            };
            rows.push(row(tr("语言", "Language"), Some(auto.into()),
                self.select("spell-lang", choices.into_iter().map(|(_, n)| n).collect(), sel, move |w, i, cx| { let v = values[i].clone(); w.set_pref(|p| p.spell_lang = v, cx) }, cx)).into_any_element());
        }
        rows.push(self.dictionary_row(window, cx));
        group("group-spelling", title, rows)
    }

    /// 自定义词典: the add field, then each word as a chip that removes it.
    fn dictionary_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let words = crate::spelling::words();
        let field = self.spelling_field(window, cx);
        let typed = !field.read(cx).text.trim().is_empty();
        let about = if words.is_empty() {
            if cfg!(mobile) { tr("学习过的单词不再标出。在拼错的单词上长按选「学习拼写」，或在这里添加。", "Words you teach are never marked. Press and hold a word and choose Learn Spelling, or add it here.") }
            else { tr("学习过的单词不再标出。在拼错的单词上右键选「学习拼写」，或在这里添加。", "Words you teach are never marked. Right-click a word and choose Learn Spelling, or add it here.") }.to_string()
        } else {
            crate::localized_format!("学习过的单词不再标出（{} 个），点单词可以移除。", "Words you teach are never marked ({}); click one to remove it.", words.len())
        };
        // on a phone under the words, the field taking what 添加 leaves (`settings::row`)
        let narrow = crate::design::rows::narrow();
        let control = crate::design::rows::Wide(div().flex_none().flex().items_center().gap(px(8.))
            .child(Field::new("spell-word").sized(FieldSize::Sm).when(narrow, |f| f.flex_1().min_w_0()).when(!narrow, |f| f.w(px(160.))).child(div().flex_1().min_w_0().child(field)))
            .child(Button::outline("spell-add").sized(ButtonSize::Sm).label(tr("添加", "Add")).disabled(!typed).on_click(cx.listener(|w, _, _, cx| w.add_spelling_word(cx)))));
        let head = row(tr("自定义词典", "Custom dictionary"), Some(about.into()), control);
        if words.is_empty() { return head.into_any_element() }
        let chips = div().w_full().px(px(16.)).pb(px(14.)).flex().flex_wrap().gap(px(6.)).children(words.into_iter().enumerate().map(|(i, w)| {
            let word = w.clone();
            Button::secondary(("spell-word-chip", i)).sized(ButtonSize::Xs).label(w).icon_end("x")
                .on_click(cx.listener(move |ws, _, _, cx| ws.remove_spelling_word(&word, cx)))
        }));
        div().w_full().flex().flex_col().child(head).child(chips).into_any_element()
    }
}
