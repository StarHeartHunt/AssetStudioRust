use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

pub trait Logger: Send + Sync {
    fn log(&self, level: LogLevel, message: String);
}

impl dyn Logger + '_ {
    pub fn debug(&self, msg: impl Into<String>) {
        self.log(LogLevel::Debug, msg.into());
    }
    pub fn info(&self, msg: impl Into<String>) {
        self.log(LogLevel::Info, msg.into());
    }
    pub fn warn(&self, msg: impl Into<String>) {
        self.log(LogLevel::Warning, msg.into());
    }
    pub fn error(&self, msg: impl Into<String>) {
        self.log(LogLevel::Error, msg.into());
    }
}

pub struct NullLogger;

impl Logger for NullLogger {
    fn log(&self, _level: LogLevel, _message: String) {}
}

pub trait ProgressReporter: Send + Sync {
    fn report(&self, current: usize, total: usize, message: Option<&str>);
}

pub struct NullProgress;

impl ProgressReporter for NullProgress {
    fn report(&self, _current: usize, _total: usize, _message: Option<&str>) {}
}

pub type SharedLogger = Arc<dyn Logger>;
pub type SharedProgress = Arc<dyn ProgressReporter>;
