//! Loading is explicit execution of trusted native code; inspection is data-only.
use crate::{Api, ABI};
use ergodis_diagnostic::Diagnostic;
use libloading::Library;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
};

static NONCE: AtomicU32 = AtomicU32::new(1);

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionEffect {
    Readout,
    Solve,
    Start,
    Advance,
    Admit,
    Cancel,
    Discover,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadoutContract {
    pub id: u32,
    pub name: String,
    pub input_format: String,
    pub output_format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<ExecutionEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_stride: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_max_bytes: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionContract {
    pub version: u32,
    pub selector: String,
    pub readouts: Vec<ReadoutContract>,
}

/// A failed provider call keeps its original ABI status even if the optional
/// diagnostic readout is absent or broken.
#[derive(Debug)]
pub struct ProviderFailure {
    pub operation: u32,
    pub status: u32,
    pub diagnostic: Result<Box<Diagnostic>, DiagnosticUnavailable>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticUnavailable {
    MissingReadout,
    InstanceFailed,
    ReadoutRejected,
    InvalidPayload,
}

fn diagnostic_selector(contract: &ExecutionContract) -> Option<u32> {
    contract
        .readouts
        .iter()
        .find(|readout| readout.name == crate::DIAGNOSTIC_READOUT_NAME)
        .map(|readout| readout.id)
}

fn diagnostic_contract(readout: &ReadoutContract) -> bool {
    readout.name == crate::DIAGNOSTIC_READOUT_NAME
        && readout.input_format == "empty.v1"
        && readout.output_format == crate::DIAGNOSTIC_READOUT_FORMAT
        && matches!(readout.effect, Some(ExecutionEffect::Readout))
        && readout.output_stride.is_none()
        && readout.output_max_bytes == Some(crate::DIAGNOSTIC_READOUT_MAX_BYTES as u32)
}

impl ExecutionContract {
    pub fn validate(&self) -> Result<(), String> {
        let identifier = |s: &str| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        };
        if self.version != 1
            || self.selector != "u32-le-prefix"
            || self.readouts.is_empty()
            || self.readouts.len() > 64
        {
            return Err("unsupported execution contract".into());
        }
        for (index, readout) in self.readouts.iter().enumerate() {
            if !identifier(&readout.name)
                || !identifier(&readout.input_format)
                || !identifier(&readout.output_format)
                || !matches!(
                    (readout.output_stride, readout.output_max_bytes),
                    (Some(1..=33_554_432), None) | (None, Some(1..=33_554_432))
                )
                || self.readouts[..index]
                    .iter()
                    .any(|r| r.id == readout.id || r.name == readout.name)
                || (readout.name == crate::DIAGNOSTIC_READOUT_NAME
                    || readout.output_format == crate::DIAGNOSTIC_READOUT_FORMAT)
                    && !diagnostic_contract(readout)
            {
                return Err("invalid readout contract".into());
            }
        }
        Ok(())
    }
}

/// Data-only descriptor inspection, shared with browser host conformance cases.
/// Absence of an execution contract means a legacy opaque provider, not inferred support.
pub fn inspect_descriptor(bytes: &[u8], manifest: &Manifest) -> Result<serde_json::Value, String> {
    if bytes.len() > crate::DESCRIPTOR_CAPACITY {
        return Err("descriptor capacity".into());
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if value["capability"].as_str() != Some(&manifest.capability)
        || value["schema"].as_str() != Some(&manifest.schema)
    {
        return Err("descriptor does not match manifest".into());
    }
    if let Some(contract) = value.get("execution_contract") {
        let contract: ExecutionContract =
            serde_json::from_value(contract.clone()).map_err(|e| e.to_string())?;
        contract.validate()?;
    }
    Ok(value)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub abi: u32,
    pub capability: String,
    pub schema: String,
    pub target: String,
    pub artifact: String,
    pub sha256: String,
    pub imports: Vec<String>,
}

impl Manifest {
    pub fn inspect(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 65536 {
            return Err("manifest capacity".into());
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if value.abi != ABI
            || value.capability.is_empty()
            || value.schema.is_empty()
            || value.artifact.is_empty()
            || value.artifact.contains(['/', '\\'])
            || value.artifact == "."
            || value.artifact == ".."
            || value.sha256.len() != 64
            || !value
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("incompatible manifest".into());
        }
        Ok(value)
    }
}

/// Owns the library until every instance resource is destroyed. Not Send/Sync:
/// create one instance on each worker, with no shared mutable provider state.
pub struct Provider {
    api: *const Api,
    context: *mut c_void,
    _library: Library,
    failed: bool,
    descriptor: serde_json::Value,
}

impl Provider {
    /// # Safety
    /// The selected library and its dependencies must be trusted to obey Api,
    /// including constructor/destructor behavior and exclusive instance ownership.
    /// The caller must prevent artifact replacement during validation/loading.
    pub unsafe fn load(directory: &Path, manifest: &Manifest) -> Result<Self, String> {
        let expected = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
        if manifest.abi != ABI || manifest.target != expected || !manifest.imports.is_empty() {
            return Err("target, imports or ABI unavailable".into());
        }
        // Revalidate constructed manifests as well as parsed ones.
        Manifest::inspect(&serde_json::to_vec(manifest).map_err(|e| e.to_string())?)?;
        let path = directory.join(&manifest.artifact);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        if format!("{:x}", Sha256::digest(&bytes)) != manifest.sha256 {
            return Err("payload digest mismatch".into());
        }
        // SAFETY: load's caller promises a trusted, immutable provider artifact.
        let library = unsafe { Library::new(&path) }.map_err(|e| e.to_string())?;
        // SAFETY: this symbol's versioned signature is part of the trusted ABI.
        let entry =
            unsafe { library.get::<unsafe extern "C" fn() -> *const Api>(b"ergodis_module_v1\0") }
                .map_err(|e| e.to_string())?;
        // SAFETY: the trusted entry returns an aligned, live header.
        let api = unsafe { entry() };
        if api.is_null() {
            return Err("null provider API".into());
        }
        // The fixed header is checked before accessing any ABI function pointers.
        let header = api.cast::<u32>();
        // SAFETY: the trusted entry returned a live aligned header with two u32 words.
        if unsafe { *header != ABI || *header.add(1) != size_of::<Api>() as u32 } {
            return Err("provider ABI mismatch".into());
        }
        let nonce = NONCE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "instance identity exhausted")?;
        // SAFETY: validated API, fresh nonzero identity, owned until Drop.
        let context = unsafe { ((*api).create)(nonce) };
        if context.is_null() {
            return Err("provider creation failed".into());
        }
        let mut provider = Self {
            api,
            context,
            _library: library,
            failed: false,
            descriptor: serde_json::Value::Null,
        };
        let mut descriptor = [0u8; crate::DESCRIPTOR_CAPACITY];
        let size = provider
            .call(crate::DESCRIBE, 0, &[], &mut descriptor)
            .map_err(|s| format!("descriptor rejected: {s}"))?;
        provider.descriptor = inspect_descriptor(&descriptor[..size], manifest)?;
        Ok(provider)
    }

    /// The admitted descriptor, retained without another provider call.
    pub fn descriptor(&self) -> &serde_json::Value {
        &self.descriptor
    }

    /// Borrowed buffers and one coarse call; no host allocation or serialization.
    pub fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        if self.failed {
            return Err(crate::INVALID);
        }
        let input_len = u32::try_from(input.len()).map_err(|_| crate::CAPACITY)?;
        let capacity = u32::try_from(output.len()).map_err(|_| crate::CAPACITY)?;
        let mut written = 0;
        // SAFETY: live pinned library, exclusive context and disjoint borrowed buffers.
        let status = unsafe {
            ((*self.api).invoke)(
                self.context,
                operation,
                handle,
                input.as_ptr(),
                input_len,
                output.as_mut_ptr(),
                capacity,
                &mut written,
            )
        };
        if !valid_readout(status, written, capacity) {
            self.failed = true;
            return Err(crate::INVALID);
        }
        if status != crate::OK {
            return Err(status);
        }
        Ok(written as usize)
    }

    /// Call and fetch a declared diagnostic before returning a refusal. The
    /// exclusive mutable borrow prevents an intervening call on this instance.
    pub fn call_with_diagnostic(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, ProviderFailure> {
        match self.call(operation, handle, input, output) {
            Ok(size) => Ok(size),
            Err(status) => {
                let diagnostic = self.read_last_diagnostic();
                Err(ProviderFailure {
                    operation,
                    status,
                    diagnostic,
                })
            }
        }
    }

    fn read_last_diagnostic(&mut self) -> Result<Box<Diagnostic>, DiagnosticUnavailable> {
        if self.failed {
            return Err(DiagnosticUnavailable::InstanceFailed);
        }
        let Some(contract) = self
            .descriptor
            .get("execution_contract")
            .and_then(|value| serde_json::from_value::<ExecutionContract>(value.clone()).ok())
        else {
            return Err(DiagnosticUnavailable::MissingReadout);
        };
        let Some(selector) = diagnostic_selector(&contract) else {
            return Err(DiagnosticUnavailable::MissingReadout);
        };
        let mut bytes = [0u8; crate::DIAGNOSTIC_READOUT_MAX_BYTES];
        let size = self
            .call(crate::EXECUTE, 0, &selector.to_le_bytes(), &mut bytes)
            .map_err(|_| DiagnosticUnavailable::ReadoutRejected)?;
        Diagnostic::decode(&bytes[..size])
            .map(Box::new)
            .map_err(|_| DiagnosticUnavailable::InvalidPayload)
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        // SAFETY: exclusive owned instance; library field is still alive here.
        unsafe { ((*self.api).destroy)(self.context) };
    }
}

// Rejection cannot return a payload; unknown status values violate this ABI.
fn valid_readout(status: u32, written: u32, capacity: u32) -> bool {
    status <= crate::BUSY && written <= capacity && (status == crate::OK || written == 0)
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    #[test]
    fn descriptor_envelope_boundary() {
        let host: serde_json::Value =
            serde_json::from_str(include_str!("../tests/host-contract.json")).unwrap();
        let manifest: Manifest = serde_json::from_value(host["base_manifest"].clone()).unwrap();
        let mut value = serde_json::json!({"capability":manifest.capability,"schema":manifest.schema,"legal_notice":""});
        let overhead = serde_json::to_vec(&value).unwrap().len();
        value["legal_notice"] = "x".repeat(5000).into();
        assert!(inspect_descriptor(&serde_json::to_vec(&value).unwrap(), &manifest).is_ok());
        value["legal_notice"] = "x".repeat(crate::DESCRIPTOR_CAPACITY - overhead).into();
        assert!(inspect_descriptor(&serde_json::to_vec(&value).unwrap(), &manifest).is_ok());
        value["legal_notice"] = "x".repeat(crate::DESCRIPTOR_CAPACITY - overhead + 1).into();
        assert!(inspect_descriptor(&serde_json::to_vec(&value).unwrap(), &manifest).is_err());
    }

    #[test]
    fn shared_descriptor_cases() {
        let host: serde_json::Value =
            serde_json::from_str(include_str!("../tests/host-contract.json")).unwrap();
        let manifest: Manifest = serde_json::from_value(host["base_manifest"].clone()).unwrap();
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/execution-contract.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let mut value =
                serde_json::json!({"capability":manifest.capability,"schema":manifest.schema});
            if let Some(contract) = case.get("contract") {
                value["execution_contract"] = contract.clone();
            }
            assert_eq!(
                inspect_descriptor(&serde_json::to_vec(&value).unwrap(), &manifest).is_ok(),
                case["accepted"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn diagnostic_readout_contract_is_exact() {
        let readout = ReadoutContract {
            id: 9,
            name: "last-diagnostic".into(),
            input_format: "empty.v1".into(),
            output_format: crate::DIAGNOSTIC_READOUT_FORMAT.into(),
            effect: Some(ExecutionEffect::Readout),
            output_stride: None,
            output_max_bytes: Some(crate::DIAGNOSTIC_READOUT_MAX_BYTES as u32),
        };
        let contract = |readout| ExecutionContract {
            version: 1,
            selector: "u32-le-prefix".into(),
            readouts: vec![readout],
        };
        assert!(contract(readout.clone()).validate().is_ok());
        let mut forged = readout.clone();
        forged.output_max_bytes = Some(8192);
        assert!(contract(forged).validate().is_err());
        let mut forged = readout;
        forged.input_format = "raw".into();
        assert!(contract(forged).validate().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn same_instance_failure_readout_preserves_status() {
        use ergodis_diagnostic::{Class, Subject, SubjectKind};
        struct State {
            bytes: Vec<u8>,
            calls: Vec<u32>,
        }
        unsafe extern "C" fn create(_: u32) -> *mut c_void {
            std::ptr::null_mut()
        }
        unsafe extern "C" fn destroy(context: *mut c_void) {
            // SAFETY: the test's provider owns this Box exclusively.
            unsafe { drop(Box::from_raw(context.cast::<State>())) };
        }
        unsafe extern "C" fn invoke(
            context: *mut c_void,
            operation: u32,
            _: u64,
            input: *const u8,
            _: u32,
            output: *mut u8,
            capacity: u32,
            written: *mut u32,
        ) -> u32 {
            // SAFETY: test-owned state and nonoverlapping buffers obey the ABI.
            let state = unsafe { &mut *context.cast::<State>() };
            state.calls.push(operation);
            // SAFETY: written points to the live output count supplied by the test host.
            unsafe { *written = 0 };
            if operation == crate::PREPARE {
                return crate::CAPACITY;
            }
            // SAFETY: the diagnostic EXECUTE call supplies a live four-byte selector;
            // short-circuit evaluation skips the read for other operations.
            if operation != crate::EXECUTE || unsafe { *input } != 9 {
                return crate::UNSUPPORTED;
            }
            if state.bytes.len() > capacity as usize {
                return crate::CAPACITY;
            }
            // SAFETY: capacity was checked; output and written are live and disjoint
            // from the test-owned state bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(state.bytes.as_ptr(), output, state.bytes.len());
                *written = state.bytes.len() as u32;
            }
            crate::OK
        }
        static API: Api = Api {
            abi: ABI,
            size: size_of::<Api>() as u32,
            create,
            invoke,
            destroy,
        };
        let bytes = Diagnostic::new(
            "ERG.CORE.SYNTAX",
            Class::Syntax,
            "prepare",
            Subject::new(SubjectKind::Source),
        )
        .encode()
        .unwrap();
        let state = Box::new(State {
            bytes,
            calls: vec![],
        });
        let context = Box::into_raw(state).cast();
        let mut provider = Provider {
            api: &API,
            context,
            _library: libloading::os::unix::Library::this().into(),
            failed: false,
            descriptor: serde_json::json!({"execution_contract":{"version":1,"selector":"u32-le-prefix","readouts":[{"id":9,"name":"last-diagnostic","input_format":"empty.v1","output_format":"ergodis-diagnostic.v1","output_max_bytes":4096,"effect":"readout"}]}}),
        };
        let failure = provider
            .call_with_diagnostic(crate::PREPARE, 0, b"bad", &mut [])
            .unwrap_err();
        assert_eq!(failure.status, crate::CAPACITY);
        assert_eq!(failure.operation, crate::PREPARE);
        assert_eq!(failure.diagnostic.unwrap().code, "ERG.CORE.SYNTAX");
        assert_eq!(
            // SAFETY: the provider still uniquely owns this live test State.
            unsafe { &*provider.context.cast::<State>() }.calls,
            [crate::PREPARE, crate::EXECUTE]
        );
        // A malformed readout never changes the status of the failed call.
        // SAFETY: the provider uniquely owns this State and no call borrows it here.
        unsafe { &mut *provider.context.cast::<State>() }.bytes = b"bad".to_vec();
        let failure = provider
            .call_with_diagnostic(crate::PREPARE, 0, b"bad", &mut [])
            .unwrap_err();
        assert_eq!(failure.status, crate::CAPACITY);
        assert_eq!(
            failure.diagnostic,
            Err(DiagnosticUnavailable::InvalidPayload)
        );
        provider.descriptor = serde_json::Value::Null;
        let failure = provider
            .call_with_diagnostic(crate::PREPARE, 0, b"bad", &mut [])
            .unwrap_err();
        assert_eq!(failure.status, crate::CAPACITY);
        assert_eq!(
            failure.diagnostic,
            Err(DiagnosticUnavailable::MissingReadout)
        );
    }

    #[test]
    fn shared_manifest_cases() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../tests/host-contract.json")).unwrap();
        for case in corpus["manifests"].as_array().unwrap() {
            let mut value = corpus["base_manifest"].clone();
            for (key, replacement) in case["set"].as_object().unwrap() {
                value[key] = replacement.clone();
            }
            for key in case["remove"].as_array().unwrap() {
                value.as_object_mut().unwrap().remove(key.as_str().unwrap());
            }
            assert_eq!(
                Manifest::inspect(&serde_json::to_vec(&value).unwrap()).is_ok(),
                case["accepted"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
        assert!(Manifest::inspect(&vec![b' '; 65537]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn malformed_output_invalidates_native_instance() {
        static CALLS: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn create(_: u32) -> *mut c_void {
            std::ptr::null_mut()
        }
        unsafe extern "C" fn destroy(_: *mut c_void) {}
        unsafe extern "C" fn invoke(
            _: *mut c_void,
            _: u32,
            _: u64,
            _: *const u8,
            _: u32,
            _: *mut u8,
            _: u32,
            written: *mut u32,
        ) -> u32 {
            CALLS.fetch_add(1, Ordering::Relaxed);
            // SAFETY: Provider::call supplies its live, exclusively owned u32.
            unsafe {
                *written = 1;
            }
            crate::INVALID
        }
        static API: Api = Api {
            abi: ABI,
            size: size_of::<Api>() as u32,
            create,
            invoke,
            destroy,
        };
        let mut provider = Provider {
            api: &API,
            context: std::ptr::null_mut(),
            _library: libloading::os::unix::Library::this().into(),
            failed: false,
            descriptor: serde_json::Value::Null,
        };
        assert_eq!(
            provider.call(crate::EXECUTE, 1, &[], &mut [0; 8]),
            Err(crate::INVALID)
        );
        assert_eq!(
            provider.call(crate::EXECUTE, 1, &[], &mut [0; 8]),
            Err(crate::INVALID)
        );
        assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn shared_readout_cases() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../tests/host-contract.json")).unwrap();
        for case in corpus["readouts"].as_array().unwrap() {
            assert_eq!(
                valid_readout(
                    case["status"].as_u64().unwrap() as u32,
                    case["written"].as_u64().unwrap() as u32,
                    case["capacity"].as_u64().unwrap() as u32
                ),
                case["accepted"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
}
