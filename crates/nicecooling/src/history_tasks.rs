//! The tasks of the history that the user starts: the wait for a reply of the service thread, the
//! export and the image. The app model runs them, not the window: they go on while the window is
//! closed, and the next window shows their progress and their messages.

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use futures_util::future::{Either, select};
use gpui::Context;

use crate::app::AppModel;
use crate::history::HistoryDb;
use crate::history::csv::system_offset;
use crate::history::export::{Export, ExportError, Plan, proposed_name};
use crate::history::request::{HistoryReply, NOT_RUNNING};
use crate::screens::Notice;
use crate::screens::history::HistoryModel;
use crate::screens::history_image;
use crate::screens::history_tools::{
    ExportRunning, ExportUi, export_notice, image_notice, reply_notice,
};
use crate::tokens::Palette;

/// The time between two looks at the reply of the service thread, or at the progress of an export.
const POLL: Duration = Duration::from_millis(100);

/// The directory that a file dialog opens first.
fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

impl AppModel {
    /// A message for the user. It waits for the next window when none is open.
    pub fn notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.notices.push(notice);
        cx.notify();
    }

    /// Wait for the reply of the history service thread. The screens then read the store again.
    pub fn await_history(&mut self, answer: Receiver<HistoryReply>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let reply = loop {
                match answer.try_recv() {
                    Ok(reply) => break reply,
                    Err(TryRecvError::Disconnected) => break Err(NOT_RUNNING.to_owned()),
                    Err(TryRecvError::Empty) => cx.background_executor().timer(POLL).await,
                }
            };
            let _ = this.update(cx, |app, cx| {
                app.notices.extend(reply_notice(app.locale, &reply));
                app.history_changes += 1;
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask for the file of an export, then write it in the background.
    pub fn export_history(&mut self, export: ExportUi, plan: Plan, cx: &mut Context<Self>) {
        let Some(database) = self.history_path.clone() else {
            return;
        };
        let name = proposed_name(plan.range, &system_offset, "csv");
        let file = cx.prompt_for_new_path(&home(), Some(&name));
        cx.spawn(async move |this, cx| {
            let path = match file.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let failed = Err(ExportError::File(std::io::Error::other(error)));
                    let _ = this.update(cx, |app, cx| {
                        app.notices
                            .extend(export_notice(app.locale, &home(), &failed));
                        cx.notify();
                    });
                    return;
                }
                // The user closed the file dialog.
                _ => return,
            };
            let running = ExportRunning::default();
            let percent = Arc::new(AtomicU8::new(0));
            // The file dialog can be open for hours: the operation starts after it.
            let guard = this.update(cx, |app, cx| {
                let guard = app.history.as_ref()?.begin();
                if guard.is_some() {
                    app.history_export = Some(running.clone());
                } else {
                    app.notices.push(Notice {
                        title: app.locale.tr("history.export.not_started"),
                        text: app.locale.tr("history.busy"),
                        failure: true,
                    });
                }
                cx.notify();
                guard
            });
            let Ok(Some(guard)) = guard else {
                return;
            };
            let mut write = cx.background_executor().spawn({
                let (percent, path) = (percent.clone(), path.clone());
                async move {
                    let db = HistoryDb::open_reader(&database)
                        .map_err(|error| ExportError::File(std::io::Error::other(error)))?;
                    let Some(db) = db else {
                        return Err(ExportError::Store(rusqlite::Error::QueryReturnedNoRows));
                    };
                    Export {
                        db: &db,
                        columns: &export.columns,
                        plan: &plan,
                        offset: &system_offset,
                        guard,
                    }
                    .run(
                        &path,
                        |part| File::create(part),
                        &mut |value| percent.store(value, Ordering::Relaxed),
                        &running.cancel,
                    )
                }
            });
            let result = loop {
                let tick = cx.background_executor().timer(POLL);
                match select(&mut write, tick).await {
                    Either::Left((result, _)) => break result,
                    Either::Right(_) => {
                        let _ = this.update(cx, |app, cx| {
                            if let Some(running) = &mut app.history_export {
                                running.percent = percent.load(Ordering::Relaxed);
                                cx.notify();
                            }
                        });
                    }
                }
            };
            let _ = this.update(cx, |app, cx| {
                app.history_export = None;
                app.notices
                    .extend(export_notice(app.locale, &path, &result));
                app.history_changes += 1;
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask for the file of an image, then draw it in the background.
    pub fn save_history_image(
        &mut self,
        chart: HistoryModel,
        title: String,
        palette: Palette,
        cx: &mut Context<Self>,
    ) {
        let locale = self.locale;
        let name = history_image::image_name(chart.window);
        let file = cx.prompt_for_new_path(&home(), Some(&name));
        cx.spawn(async move |this, cx| {
            let (path, result) = match file.await {
                Ok(Ok(Some(path))) => {
                    let target = path.clone();
                    let write = cx.background_executor().spawn(async move {
                        let svg = history_image::svg(&chart, &title, locale, &palette);
                        history_image::write(&target, &history_image::png(&svg)?)
                    });
                    (path, write.await)
                }
                Ok(Err(error)) => (home(), Err(std::io::Error::other(error))),
                // The user closed the file dialog.
                _ => return,
            };
            let _ = this.update(cx, |app, cx| {
                app.notice(image_notice(locale, &path, &result), cx);
            });
        })
        .detach();
    }
}
