#![allow(dead_code)]

use std::num::NonZeroU64;
use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vai_api::{Argv, Exit, JobId, JobRecord, Process, Submit};

pub fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub fn queued(id: u64, command: &[&str]) -> JobRecord {
    let argv = Argv::new(command.iter().map(ToString::to_string).collect()).unwrap();
    let id = JobId::try_from(NonZeroU64::new(id).unwrap().get()).unwrap();
    JobRecord::queued(id, &Submit::new(argv, PathBuf::from("/tmp")), 0)
}

pub fn running(id: u64, command: &[&str]) -> JobRecord {
    let mut job = queued(id, command);
    job.mark_running().unwrap();
    job.record_spawn(
        1,
        Process::new(100).unwrap(),
        std::collections::BTreeMap::default(),
    )
    .unwrap();
    job
}

pub fn succeeded(id: u64, command: &[&str]) -> JobRecord {
    let mut job = running(id, command);
    job.end(vai_api::JobState::Succeeded, 2, Some(Exit::Code(0)))
        .unwrap();
    job
}

pub fn failed(id: u64, command: &[&str]) -> JobRecord {
    let mut job = running(id, command);
    job.end(vai_api::JobState::Failed, 2, Some(Exit::Code(1)))
        .unwrap();
    job
}
