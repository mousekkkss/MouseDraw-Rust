//! Keep protected input out of egui galleys, output events and undo records.
//! The editor mutates only a same-length mask; the actual insertion payload
//! is held separately, bound to one field and one edit session.
use super::{Desk, Editor, Id, ImeEvent, Ui};
use std::{collections::VecDeque, ops::Range};
use zeroize::{Zeroize, Zeroizing};

const MASK: char = '•';
const MAX_CHARS: usize = 8192;
const MAX_BUFFERED_BYTES: usize = MAX_CHARS * 4;

#[derive(Default)]
pub(super) struct Protected {
    pub(super) seen: Option<Id>,
    pub(super) active: Option<Id>,
    pending: VecDeque<(Id, Zeroizing<String>)>,
    limit: usize,
}

impl Protected {
    pub(super) fn reset(&mut self) {
        self.active = None;
        self.seen = None;
        self.pending.clear();
    }
}

struct Buffer<'a> {
    id: Id,
    real: &'a mut Zeroizing<String>,
    visible: String,
    pending: &'a mut VecDeque<(Id, Zeroizing<String>)>,
    changed: bool,
}

fn byte(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(n,_)| n)
}

impl Buffer<'_> {
    fn replace(&mut self, range: Range<usize>, insert: &str) {
        let from = byte(self.real,range.start);
        let to = byte(self.real,range.end);
        let mut new = Zeroizing::new(String::with_capacity(self.real.len() - (to-from) + insert.len()));
        new.push_str(&self.real[..from]);
        new.push_str(insert);
        new.push_str(&self.real[to..]);
        *self.real = new;
        self.visible = MASK.to_string().repeat(self.real.chars().count());
        self.changed = true;
    }
}

impl egui::TextBuffer for Buffer<'_> {
    fn is_mutable(&self) -> bool { true }
    fn as_str(&self) -> &str { &self.visible }

    fn insert_text(&mut self, text: &str, index: usize) -> usize {
        if !text.chars().all(|c| c == MASK)
            || self.pending.front().is_none_or(|(id,_)| *id != self.id)
        {
            return 0;
        }
        let Some((_,value)) = self.pending.pop_front() else {return 0;};
        let count = text.chars().count();
        let end = byte(&value,count);
        if end == 0 {return 0;}
        self.replace(index..index, &value[..end]);
        value[..end].chars().count()
    }

    fn delete_char_range(&mut self, range: Range<usize>) {
        if !range.is_empty() {self.replace(range, "");}
    }

    // A historical mask is never a valid replacement credential.
    fn replace_with(&mut self, _: &str) {}
}

impl Editor {
    /// Use a stable, non-secret salt. The caller owns and clears the
    /// temporary editing value when its dialog closes or a save succeeds.
    pub(crate) fn secret(
        &mut self, ui: &mut egui::Ui, salt: &'static str,
        value: &mut Zeroizing<String>, hint: &str, limit: usize,
    ) -> egui::Response {
        let id = ui.make_persistent_id(("protected-input",salt));
        let mut buffer = Buffer {
            id, visible: MASK.to_string().repeat(value.chars().count()), real:value,
            pending: &mut self.protected.pending, changed:false,
        };
        let mut output = egui::TextEdit::singleline(&mut buffer)
            .id(id).password(true).char_limit(limit.clamp(1, MAX_CHARS))
            .desired_width(f32::INFINITY).hint_text(hint).show(ui);
        if buffer.changed { output.response.mark_changed(); }
        output.state.clear_undoer();
        output.state.store(ui.ctx(),id);
        if output.response.has_focus() {
            super::reveal_row(ui, &output.response);
            self.protected.seen = Some(id);
            self.protected.limit = limit.clamp(1,MAX_CHARS);
        }
        output.response
    }
}

impl Desk {
    pub(super) fn protect_input(&mut self, event: &mut Ui) -> bool {
        let Some(id) = self.ime.protected.active else {return false;};
        let paste = matches!(event, Ui::Paste(_));
        let value = match event {
            Ui::Ime(ImeEvent::Preedit(text)) => {
                let mark = !text.is_empty();
                text.zeroize();
                if mark {text.push(MASK);}
                return false;
            }
            Ui::Ime(ImeEvent::Commit(value)) => {
                self.clear_preedit();
                Zeroizing::new(std::mem::take(value))
            }
            Ui::Text(value) | Ui::Paste(value) => Zeroizing::new(std::mem::take(value)),
            _ => return false,
        };
        if self.ime.field != Some(id) || value.is_empty() {return true;}
        if !paste && matches!(value.as_str(),"\n"|"\r"|"\r\n") {
            self.commit_text("\n");
            return true;
        }
        if !self.ime.draft.is_empty() {return true;}
        let pending = &mut self.ime.protected.pending;
        if pending.len() >= 256 || value.len() > MAX_BUFFERED_BYTES
            || pending.iter().map(|(_,s)| s.len()).sum::<usize>() + value.len() > MAX_BUFFERED_BYTES
            || value.chars().count() > self.ime.protected.limit || value.chars().any(char::is_control)
        {
            self.message = "请使用长度合适且不含换行的单行内容".into();
            return true;
        }
        let mask = MASK.to_string().repeat(value.chars().count());
        pending.push_back((id,value));
        self.raw.events.push(Ui::Text(mask));
        true
    }
}
