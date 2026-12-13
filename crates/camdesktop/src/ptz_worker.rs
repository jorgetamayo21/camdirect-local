use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cam_core::{Axis, CameraConfig, PtzClient};
use crossbeam_channel::{Sender, unbounded};

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Start(Axis, u8),
    Stop(u8),
    Auto(u8),
    Goto(u8),
    Set(u8),
    Clear(u8),
}

pub struct PtzWorker {
    tx: Sender<Command>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    handle: Option<JoinHandle<()>>,
}

impl PtzWorker {
    pub fn new(config: &CameraConfig) -> Self {
        let (tx, rx) = unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let worker_stop = Arc::clone(&stop);
        let worker_error = Arc::clone(&error);
        let camera = config.clone();
        let handle = thread::spawn(move || {
            let client = PtzClient::new(&camera);
            let mut deadline: Option<Instant> = None;
            loop {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(command) => {
                        let result = match command {
                            Command::Start(axis, speed) => {
                                let result = client.move_continuous(axis, speed);
                                if result.is_ok() {
                                    deadline = Some(Instant::now() + Duration::from_secs(2));
                                }
                                result
                            }
                            Command::Stop(speed) => {
                                deadline = None;
                                client.stop(speed)
                            }
                            Command::Auto(speed) => client.auto(speed),
                            Command::Goto(number) => client.go_preset(number),
                            Command::Set(number) => client.save_preset(number),
                            Command::Clear(number) => client.clear_preset(number),
                        };
                        match result {
                            Ok(()) => {
                                if let Ok(mut value) = worker_error.lock() {
                                    *value = None;
                                }
                            }
                            Err(err) => {
                                if let Ok(mut value) = worker_error.lock() {
                                    *value = Some(err.to_string());
                                }
                            }
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                        if deadline.is_some_and(|value| Instant::now() >= value) {
                            let _ = client.stop(20);
                            deadline = None;
                        }
                        if worker_stop.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
            let _ = client.stop(20);
        });
        Self {
            tx,
            stop,
            error,
            handle: Some(handle),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|value| value.clone())
    }
}

impl Drop for PtzWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop(20));
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
