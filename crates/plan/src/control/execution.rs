//! Bounded cold command exchange with an independently owned live execution.
use super::{Campaign, ControlError, MAX_FRAME_BYTES};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

struct Status {
    value: Value,
    pending: bool,
}

#[derive(Clone)]
pub struct ExecutionControl {
    sender: mpsc::SyncSender<Value>,
    status: Arc<Mutex<Status>>,
}

pub struct ExecutionCommands {
    receiver: mpsc::Receiver<Value>,
    control: ExecutionControl,
}

impl ExecutionControl {
    /// Queueing never acknowledges installation; only the idle owner does that.
    pub fn submit(&self, request: Value) -> Result<Value, ControlError> {
        if serde_json::to_vec(&request)?.len() > MAX_FRAME_BYTES / 2 {
            return Err(ControlError::Invalid(
                "execution command exceeds bound".into(),
            ));
        }
        let mut s = self
            .status
            .lock()
            .map_err(|_| ControlError::Invalid("execution status poisoned".into()))?;
        if s.pending || s.value["state"] == "terminal" {
            return Err(ControlError::Invalid(
                "execution unavailable or command pending".into(),
            ));
        }
        if request["expect_epoch"].as_u64().is_none() || request["expect_epoch"] != s.value["epoch"]
        {
            return Err(ControlError::Invalid("stale execution epoch".into()));
        }
        self.sender
            .try_send(request)
            .map_err(|_| ControlError::Invalid("execution owner unavailable".into()))?;
        s.pending = true;
        Ok(json!({"state":"pending","epoch":s.value["epoch"]}))
    }

    pub fn status(&self) -> Result<Value, ControlError> {
        let s = self
            .status
            .lock()
            .map_err(|_| ControlError::Invalid("execution status poisoned".into()))?;
        Ok(json!({"pending":s.pending,"owner":s.value}))
    }
}

impl ExecutionCommands {
    pub fn try_recv(&self) -> Option<Value> {
        self.receiver.try_recv().ok()
    }

    /// A held owner blocks here, outside all solver calls. None is a timeout.
    pub fn recv(&self, timeout: Option<Duration>) -> Option<Value> {
        match timeout {
            Some(timeout) => self.receiver.recv_timeout(timeout).ok(),
            None => self.receiver.recv().ok(),
        }
    }

    pub fn publish(&self, status: Value, settled: bool) -> Result<(), ControlError> {
        if serde_json::to_vec(&status)?.len() > MAX_FRAME_BYTES / 2
            || status["epoch"].as_u64().is_none()
        {
            return Err(ControlError::Invalid(
                "invalid execution acknowledgement".into(),
            ));
        }
        let mut s = self
            .control
            .status
            .lock()
            .map_err(|_| ControlError::Invalid("execution status poisoned".into()))?;
        s.value = status;
        if settled {
            s.pending = false;
        }
        Ok(())
    }
}

impl Campaign {
    /// Register only live host-owned executions before starting the socket server.
    pub fn register_execution(
        &mut self,
        id: &str,
        initial: Value,
    ) -> Result<(ExecutionControl, ExecutionCommands), ControlError> {
        if id.is_empty()
            || id.len() > 128
            || self.executions.len() >= 64
            || self.executions.contains_key(id)
            || initial["epoch"].as_u64().is_none()
        {
            return Err(ControlError::Invalid(
                "execution registration rejected".into(),
            ));
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let control = ExecutionControl {
            sender,
            status: Arc::new(Mutex::new(Status {
                value: initial,
                pending: false,
            })),
        };
        self.executions.insert(id.into(), control.clone());
        Ok((control.clone(), ExecutionCommands { receiver, control }))
    }

    pub(super) fn execution_control(
        &self,
        action: &str,
        args: &Value,
    ) -> Result<Value, ControlError> {
        let id = super::required_str(args, "execution")?;
        let control = self
            .executions
            .get(id)
            .ok_or_else(|| ControlError::Invalid("unknown live execution".into()))?;
        if action == "status" {
            return control.status();
        }
        let mut request = args.clone();
        request["action"] = action.into();
        control.submit(request)
    }
}

#[cfg(test)]
mod tests;
