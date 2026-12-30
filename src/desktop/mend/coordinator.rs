// The event loop owns all transitions, including advancing to the next file.
use super::*;

impl Mend {
    fn advance(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    fn start_next(&mut self, mode: Mode) -> bool {
        let Some(path) = self.activity.next() else {
            return false;
        };
        self.status = self.activity.progress("Repairing…");
        self.job = Some(Job::start(path, mode));
        true
    }

    fn cancel(&mut self, id: u64) {
        if self.serial != id {
            return;
        }
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
            if !matches!(job.mode, Mode::Preview(..)) {
                self.activity.stopped = true;
            }
            self.status = "Cancelling…".into();
        }
    }

    fn poll(&mut self, msg: &mut String) -> Option<(Job, Answer)> {
        let job = self.job.as_ref()?;
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                let progress = job.progress.lock().unwrap().take();
                if let Some(text) = progress
                    && !job.cancel.load(Ordering::Relaxed)
                {
                    self.status = match job.mode {
                        Mode::Preview(..) => text,
                        _ => self.activity.progress(&text),
                    };
                    msg.clone_from(&self.status);
                }
                return None;
            }
            Err(TryRecvError::Disconnected) => Err("The repair failed".into()),
        };
        Some((self.job.take()?, result))
    }
}

impl Player {
    fn repair_menu(&mut self, prompt: Prompt) {
        self.ui.menu = Some(Menu::Hevc(prompt));
        self.ui.page = 0;
        self.ui.focus = None;
    }

    pub(in crate::desktop) fn mend(&mut self, choice: Choice) {
        if let Choice::Cancel(id) = choice {
            self.ui.mend.cancel(id);
            self.repair_menu(Prompt::Activity(0));
            return;
        }
        if self.ui.mend.busy() {
            self.msg = "A repair is already running".into();
            self.repair_menu(Prompt::Activity(0));
            return;
        }
        match choice {
            Choice::PlanBatch => self.plan_batch(),
            Choice::BeginBatch(id) => self.begin_batch(id),
            Choice::Start(depth, id) if id == self.ui.generation => {
                let path = self.list.get(self.idx).cloned();
                self.mend_file(path, Mode::Normal(depth));
            }
            Choice::Preview(id) if id == self.ui.generation => {
                let path = self.list.get(self.idx).cloned();
                self.mend_file(path, Mode::Preview(id, false))
            }
            Choice::Compare(id) => self.original(id, true),
            Choice::Also(id) => self.original(id, false),
            _ => self.msg = "Reopen the repair menu".into(),
        }
    }

    fn original(&mut self, id: u64, preview: bool) {
        let Some(offer) = &self.ui.mend.offer else {
            return;
        };
        if offer.id != id || self.list.get(self.idx) != Some(&offer.primary) {
            self.msg = "Reopen the original to repair it again.".into();
            return;
        }
        let mode = if preview {
            Mode::Preview(id, true)
        } else {
            Mode::Additional(offer.other, offer.primary.clone())
        };
        self.mend_file(Some(offer.original.clone()), mode)
    }

    fn plan_batch(&mut self) {
        let id = self.ui.mend.advance();
        self.ui.mend.plan = Some(Plan::new(id, &self.list));
        self.repair_menu(Prompt::Batch(id));
    }

    fn begin_batch(&mut self, id: u64) {
        let mend = &mut self.ui.mend;
        let Some(plan) = mend.plan.take() else { return };
        if plan.id != id || mend.serial != id || plan.files.is_empty() {
            return;
        }
        mend.offer = None;
        mend.ready = None;
        mend.activity = Activity::new(id, plan.files, true);
        mend.start_next(Mode::Batch);
        self.msg = mend.status.clone();
        self.repair_menu(Prompt::Activity(0));
    }

    pub(super) fn mend_file(&mut self, file: Option<PathBuf>, mode: Mode) {
        let Some(damaged) = file else {
            self.msg = "Open the damaged file first".into();
            return;
        };
        let mend = &mut self.ui.mend;
        if mend.busy() || bear_player::network::remote(&damaged) {
            self.msg = "Repair one local recording at a time".into();
            return;
        }
        if mode.inputs().0 == Some(damaged.as_path()) {
            self.msg = "Choose another file from the same camera or app".into();
            return;
        }
        let id = mend.advance();
        mend.ready = None;
        if matches!(mode, Mode::Preview(..)) {
            mend.status = "Comparing HEVC bit depths…".into();
            mend.job = Some(Job::start(damaged, mode));
        } else {
            mend.offer = None;
            mend.activity = Activity::new(id, vec![damaged], false);
            mend.start_next(mode);
        }
        self.msg = mend.status.clone();
        if self.ui.menu.is_none() {
            self.repair_menu(Prompt::Activity(0));
        }
    }

    pub(in crate::desktop) fn update_mend(&mut self) {
        self.expire_repair();
        let mend = &mut self.ui.mend;
        let Some((job, result)) = mend.poll(&mut self.msg) else {
            return;
        };
        match result {
            Ok(Outcome::Preview(image)) => self.show_depth(&job, image),
            Err(e) if matches!(job.mode, Mode::Preview(..)) => {
                mend.status = e;
                let current = self.ui.generation;
                if matches!(job.mode, Mode::Preview(id, _) if id == current) {
                    self.msg.clone_from(&mend.status)
                }
            }
            Ok(Outcome::Saved(done)) => {
                mend.activity.saved(&done);
                if !matches!(job.mode, Mode::Batch) && !mend.activity.stopped {
                    mend.status = activity::message(&done);
                    self.show_repair(&job, *done);
                    return;
                }
                self.next_repair()
            }
            Err(e) => self.repair_failed(&job, e),
        }
    }

    fn expire_repair(&mut self) {
        let generation = self.ui.generation;
        let mend = &mut self.ui.mend;
        if let Some(job) = &mend.job
            && let Mode::Preview(id, _) = job.mode
            && id != generation
        {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if !matches!(self.ui.menu, Some(Menu::Hevc(Prompt::Batch(_)))) {
            mend.plan = None;
        }
        if mend.offer.as_ref().is_some_and(|o| o.id != generation) {
            mend.offer = None;
        }
        if mend
            .ready
            .as_ref()
            .is_some_and(|r| r.generation != generation)
        {
            mend.ready = None;
            if matches!(self.ui.menu, Some(Menu::Hevc(Prompt::Preview(_)))) {
                self.ui.menu = None
            }
        }
    }

    fn repair_failed(&mut self, job: &Job, reason: String) {
        let mend = &mut self.ui.mend;
        mend.activity.failed(reason.clone());
        if matches!(job.mode, Mode::Batch) || mend.activity.stopped {
            self.next_repair()
        } else {
            mend.status = reason.clone();
            self.msg = reason
        }
    }

    fn next_repair(&mut self) {
        let mend = &mut self.ui.mend;
        if !mend.start_next(Mode::Batch) {
            mend.status = mend.activity.summary();
        }
        self.msg = mend.status.clone();
    }

    fn show_depth(&mut self, job: &Job, image: RepairPreview) {
        let Mode::Preview(generation, comparison) = job.mode else {
            return;
        };
        let mend = &mut self.ui.mend;
        let id = mend.serial;
        let stale = generation != self.ui.generation;
        if stale || job.cancel.load(Ordering::Relaxed) {
            mend.status = "Preview cancelled".into();
            if !stale {
                self.msg = mend.status.clone();
            }
            return;
        }
        mend.ready = Some(Ready {
            id,
            generation,
            comparison,
            image,
        });
        mend.status = "HEVC comparison ready".into();
        self.msg = mend.status.clone();
        let open = self.ui.menu == Some(Menu::Hevc(Prompt::Activity(0)));
        if open && self.ui.asking.is_none() {
            self.repair_menu(Prompt::Preview(id))
        }
    }
}
