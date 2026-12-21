//! Operators for graph nodes.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use const_regex::match_regex;

use crate::data::Data;
use crate::data_spec::DataSpec;
use crate::data_type::DataType;

/// The top-level namespace for operators from one developer or organization.
///
/// The standard library uses `std`. Other developers use a domain they control.
/// Domains use at least two lowercase ASCII labels, with internationalized names
/// supplied in Punycode. Domain names are stored without a trailing dot.
///
/// ```
/// use kaleido_core::operator::RootModule;
///
/// assert_eq!("std".parse::<RootModule>()?, RootModule::Std);
/// const DOMAIN: RootModule = RootModule::from_domain("example.com");
/// let domain = "example.com.".parse::<RootModule>()?;
/// assert_eq!(domain, DOMAIN);
/// assert_eq!(domain.as_str(), "example.com");
/// assert!(matches!(domain, RootModule::Domain(name) if name.as_str() == "example.com"));
/// assert!("Example.COM".parse::<RootModule>().is_err());
/// assert!("https://example.com".parse::<RootModule>().is_err());
/// assert!("192.0.2.1".parse::<RootModule>().is_err());
/// assert!("example.com\0suffix".parse::<RootModule>().is_err());
/// assert!(format!("{}.com", "a".repeat(63)).parse::<RootModule>().is_ok());
/// assert!(format!("{}.com", "a".repeat(64)).parse::<RootModule>().is_err());
/// # Ok::<(), kaleido_core::operator::InvalidRootModule>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RootModule {
    /// The reserved namespace for standard operators.
    Std,
    /// A namespace based on the developer's domain.
    Domain(DomainName),
}

impl RootModule {
    /// Creates a namespace from a canonical domain literal.
    ///
    /// # Panics
    ///
    /// Panics if `domain` is invalid, contains uppercase letters, or ends in a dot.
    pub const fn from_domain(domain: &'static str) -> Self {
        assert!(valid_domain(domain), "invalid canonical domain name");
        Self::Domain(DomainName(Cow::Borrowed(domain)))
    }

    /// Returns the canonical namespace name.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Std => "std",
            Self::Domain(domain) => domain.as_str(),
        }
    }
}

impl fmt::Display for RootModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RootModule {
    type Err = InvalidRootModule;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        if name == Self::Std.as_str() {
            return Ok(Self::Std);
        }

        let domain = name.strip_suffix('.').unwrap_or(name);
        if !valid_domain(domain) {
            return Err(InvalidRootModule);
        }

        Ok(Self::Domain(DomainName(Cow::Owned(domain.to_owned()))))
    }
}

const fn valid_domain(domain: &str) -> bool {
    const MAX_DOMAIN_LEN: usize = 253;
    let bytes = domain.as_bytes();
    if bytes.len() > MAX_DOMAIN_LEN || match_regex!(r"\x00", bytes) {
        return false;
    }

    // const_regex supports a start anchor. Use a NUL byte to mark the end of the input.
    let mut terminated = [0; MAX_DOMAIN_LEN + 1];
    let (input, _) = terminated.split_at_mut(bytes.len() + 1);
    let (domain_bytes, _) = input.split_at_mut(bytes.len());
    domain_bytes.copy_from_slice(bytes);
    match_regex!(
        r"^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\x00",
        input
    ) && match_regex!(r"\.[0-9-]*[a-z][a-z0-9-]*\x00", input)
}

/// A validated domain name in lowercase without a trailing dot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DomainName(Cow<'static, str>);

impl DomainName {
    /// Returns the canonical domain name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An invalid root module name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidRootModule;

impl fmt::Display for InvalidRootModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("expected `std` or a domain name with at least two lowercase ASCII labels")
    }
}

impl std::error::Error for InvalidRootModule {}

/// An operator namespace identified by its root and path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Module {
    /// The top-level namespace containing this module.
    pub root: RootModule,
    /// Path segments in order from the root. An empty path identifies the root itself.
    pub path: &'static [&'static str],
}

/// Input and output port types for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorSignature {
    /// Input types and their requirements in port order.
    pub inputs: Vec<(DataType, InputRequirement)>,
    /// CPU or GPU output types and their requirements in port order.
    pub outputs: Vec<(DataType, OutputRequirement)>,
}

/// Whether an input port requires a value for evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRequirement {
    /// The caller must supply a value.
    Required,
    /// The caller may omit the value.
    Optional,
}

/// Whether an output port always produces a value on successful evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputRequirement {
    /// The operator must produce a value.
    Required,
    /// The operator may omit the value.
    Optional,
}

/// Size-resolved input and output port specifications for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortSpecs {
    /// Input specifications and their requirements in port order.
    pub inputs: Vec<(DataSpec, InputRequirement)>,
    /// CPU or GPU output specifications and their requirements in port order.
    pub outputs: Vec<(DataSpec, OutputRequirement)>,
}

/// The port outputs and GPU command buffers produced by one evaluation.
pub type EvaluationResult =
    Result<(Vec<Option<Data>>, Vec<wgpu::CommandBuffer>), Box<dyn std::error::Error + Send + Sync>>;

/// Evaluates a graph node and records any GPU work for the runtime to submit.
///
/// Operators can be moved between threads and accessed through shared references.
pub trait Operator: Send + Sync {
    /// The module to which this operator implementation belongs.
    const MODULE: Module;

    /// Returns the module of this operator. Operator enums forward this to their variant.
    fn module(&self) -> Module {
        Self::MODULE
    }

    /// Returns the operator's human-readable name.
    ///
    /// Callers may query the name every frame, cache it, or skip the query entirely.
    /// Keep this method cheap and free of side effects.
    fn display_name(&self) -> &str;

    /// Returns the size-resolved specifications for the input and output ports.
    fn port_specs(&self) -> PortSpecs;

    /// Consumes inputs and returns outputs in port order and command buffers in submission order.
    ///
    /// Callers supply one entry per input port. Required inputs must be `Some`,
    /// and omitted optional inputs are passed as `None`.
    /// Successful evaluations return one entry per output port. Required outputs
    /// must be `Some`, and omitted optional outputs are returned as `None`.
    ///
    /// CPU outputs are ready on return. GPU outputs can depend on the returned commands.
    /// An evaluation without GPU work returns an empty command list.
    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult;
}
