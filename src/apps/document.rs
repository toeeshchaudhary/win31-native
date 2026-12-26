//! File > New/Open/Save handling shared by the document programs: which dialogs to show and
//! in what order. The program itself only loads, saves and clears.

use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::fs;

const TAG_OPEN: u32 = 101;
const TAG_SAVE_AS: u32 = 102;
const TAG_SAVE_CHANGES: u32 = 103;
const TAG_OVERWRITE: u32 = 104;

/// What the program has to do now.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    None,
    New,
    Load(String),
    /// Followed by a call to `saved` or `abandon`.
    Save(String),
}

/// What to do once unsaved changes have been dealt with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Next {
    New,
    Open,
    Close,
}

pub struct Document {
    app: &'static str,
    /// Suggested by Save As; its extension is added to names typed without one.
    default_path: &'static str,
    pub path: Option<String>,
    next: Option<Next>,
    /// Path awaiting confirmation to overwrite.
    pending: String,
}

impl Document {
    pub fn new(app: &'static str, default_path: &'static str) -> Self {
        Self { app, default_path, path: None, next: None, pending: String::new() }
    }

    pub fn title(&self, modified: bool) -> String {
        let marker = if modified { "*" } else { "" };
        format!("{} - {}{marker}", self.app, self.name())
    }

    fn name(&self) -> &str {
        self.path.as_deref().map_or("(Untitled)", fs::file_name)
    }

    /// Goes on to `next`, first asking about unsaved changes if there are any.
    pub fn leave(&mut self, next: Next, modified: bool, ctx: &mut Ctx) -> Act {
        self.next = Some(next);
        if !modified {
            return self.proceed(ctx);
        }
        let text = format!("{} has changed.\n\nDo you want to save the changes?", self.name());
        ctx.ask(TAG_SAVE_CHANGES, self.app, &text, "exclamation", Buttons::YesNoCancel);
        Act::None
    }

    pub fn save(&mut self, ctx: &mut Ctx) -> Act {
        match self.path.clone() {
            Some(path) => Act::Save(path),
            None => {
                self.save_as(ctx);
                Act::None
            }
        }
    }

    pub fn save_as(&self, ctx: &mut Ctx) {
        let path = self.path.as_deref().unwrap_or(self.default_path);
        ctx.prompt(TAG_SAVE_AS, "Save As", "File Name:", path);
    }

    /// The file was written; carries on with whatever was waiting for that.
    pub fn saved(&mut self, path: String, ctx: &mut Ctx) -> Act {
        self.path = Some(path);
        self.proceed(ctx)
    }

    /// Saving failed or was cancelled, so nothing may be closed or replaced.
    pub fn abandon(&mut self) {
        self.next = None;
    }

    fn proceed(&mut self, ctx: &mut Ctx) -> Act {
        match self.next.take() {
            Some(Next::New) => {
                self.path = None;
                return Act::New;
            }
            Some(Next::Open) => {
                let dir = fs::parent(self.path.as_deref().unwrap_or(self.default_path));
                ctx.prompt(TAG_OPEN, "Open", "File Name:", &fs::join(&dir, ""));
            }
            Some(Next::Close) => ctx.close(),
            None => {}
        }
        Act::None
    }

    pub fn dialog(&mut self, tag: u32, result: &DialogResult, ctx: &mut Ctx) -> Act {
        match (tag, result) {
            (TAG_OPEN, DialogResult::Ok(path)) => return Act::Load(path.clone()),
            (TAG_SAVE_AS, DialogResult::Ok(path)) => match ctx.fs.canonical(path) {
                Err(e) => {
                    self.abandon();
                    ctx.error(self.app, e);
                }
                Ok(mut path) => {
                    if fs::extension(&path).is_empty() && !ctx.fs.is_dir(&path) {
                        path = format!("{path}.{}", fs::extension(self.default_path));
                        path = ctx.fs.canonical(&path).unwrap_or(path);
                    }
                    if !ctx.fs.exists(&path) || self.path.as_ref() == Some(&path) {
                        return Act::Save(path);
                    }
                    let text =
                        format!("{path}\nThis file already exists.\n\nReplace existing file?");
                    ctx.ask(TAG_OVERWRITE, "Save As", &text, "exclamation", Buttons::YesNo);
                    self.pending = path;
                }
            },
            (TAG_OVERWRITE, DialogResult::Yes) => {
                return Act::Save(std::mem::take(&mut self.pending));
            }
            (TAG_SAVE_CHANGES, DialogResult::Yes) => return self.save(ctx),
            (TAG_SAVE_CHANGES, DialogResult::No) => return self.proceed(ctx),
            (TAG_SAVE_AS | TAG_SAVE_CHANGES | TAG_OVERWRITE, _) => self.abandon(),
            _ => {}
        }
        Act::None
    }
}
