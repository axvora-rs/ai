//! Versioned prompts with explicit trust, role, and data-classification boundaries.

use std::collections::{BTreeMap, BTreeSet};

use crate::{ChatMessage, ChatRole, DataClassification};

/// Prompt rendering failures. Values and template contents are never included.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum PromptError {
    /// Invalid prompt identity, locale, variable, or size.
    #[error("invalid prompt definition or input")]
    InvalidDefinition,
    /// A referenced variable is absent or not allowed in its target role.
    #[error("prompt variable is missing or has an invalid trust classification")]
    InvalidVariable,
    /// Secret or restricted data must not be put into a prompt.
    #[error("restricted data is not allowed in prompts")]
    RestrictedData,
    /// Prompt version already exists or does not exist.
    #[error("prompt version conflict or missing version")]
    VersionConflict,
}

/// Intended trust of a variable value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptTrust {
    /// Application-controlled, reviewed configuration or instructions.
    TrustedApplication,
    /// Caller-provided or otherwise untrusted text.
    UntrustedUser,
    /// Untrusted content returned by retrieval.
    UntrustedRetrieved,
}

/// A prompt value whose text is omitted from Debug output.
#[derive(Clone)]
pub struct PromptValue {
    text: String,
    classification: DataClassification,
    trust: PromptTrust,
}

impl PromptValue {
    /// Creates a bounded prompt input with caller-assigned trust and sensitivity.
    pub fn new(
        text: impl Into<String>,
        classification: DataClassification,
        trust: PromptTrust,
    ) -> Result<Self, PromptError> {
        let text = text.into();
        if text.is_empty() || text.len() > 32_000 {
            return Err(PromptError::InvalidDefinition);
        }
        if matches!(
            classification,
            DataClassification::Confidential | DataClassification::Restricted
        ) {
            return Err(PromptError::RestrictedData);
        }
        Ok(Self {
            text,
            classification,
            trust,
        })
    }
}

/// Message role into which a template variable is rendered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptLocation {
    /// Trusted system instruction message.
    System,
    /// Untrusted user message, including retrieved source text.
    User,
}

/// Validated variable declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PromptVariable {
    /// Stable variable name used as `${name}` in the template.
    pub name: String,
    /// Message role this value may enter.
    pub location: PromptLocation,
    /// Per-variable UTF-8 byte limit.
    pub max_bytes: usize,
}

/// Immutable, explicitly versioned prompt template.
#[derive(Clone)]
pub struct PromptTemplate {
    id: String,
    version: String,
    locale: String,
    system_template: String,
    user_template: String,
    variables: BTreeMap<String, PromptVariable>,
}

impl PromptTemplate {
    /// Validates identity, size, and exact correspondence between variables and placeholders.
    pub fn new(
        id: impl Into<String>,
        version: impl Into<String>,
        locale: impl Into<String>,
        system_template: impl Into<String>,
        user_template: impl Into<String>,
        variables: Vec<PromptVariable>,
    ) -> Result<Self, PromptError> {
        let id = id.into();
        let version = version.into();
        let locale = locale.into();
        let system_template = system_template.into();
        let user_template = user_template.into();
        if !valid_id(&id)
            || !valid_id(&version)
            || !valid_locale(&locale)
            || system_template.is_empty()
            || system_template.len() > 32_000
            || user_template.is_empty()
            || user_template.len() > 32_000
        {
            return Err(PromptError::InvalidDefinition);
        }
        let mut definitions = BTreeMap::new();
        for variable in variables {
            if !valid_id(&variable.name)
                || variable.max_bytes == 0
                || variable.max_bytes > 32_000
                || definitions
                    .insert(variable.name.clone(), variable)
                    .is_some()
            {
                return Err(PromptError::InvalidDefinition);
            }
        }
        let system_placeholders = placeholders(&system_template)?;
        let user_placeholders = placeholders(&user_template)?;
        let declared: BTreeSet<_> = definitions.keys().map(String::as_str).collect();
        let used: BTreeSet<_> = system_placeholders
            .iter()
            .chain(&user_placeholders)
            .map(String::as_str)
            .collect();
        if used != declared
            || system_placeholders.iter().any(|name| {
                definitions
                    .get(name)
                    .is_none_or(|v| v.location != PromptLocation::System)
            })
            || user_placeholders.iter().any(|name| {
                definitions
                    .get(name)
                    .is_none_or(|v| v.location != PromptLocation::User)
            })
        {
            return Err(PromptError::InvalidDefinition);
        }
        Ok(Self {
            id,
            version,
            locale,
            system_template,
            user_template,
            variables: definitions,
        })
    }

    /// Stable prompt identifier.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Immutable prompt version.
    pub fn version(&self) -> &str {
        &self.version
    }
    /// Locale associated with this version.
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Renders a trusted system message and a separate user message.
    pub fn render(
        &self,
        inputs: BTreeMap<String, PromptValue>,
    ) -> Result<Vec<ChatMessage>, PromptError> {
        if inputs.len() != self.variables.len()
            || inputs.keys().any(|key| !self.variables.contains_key(key))
        {
            return Err(PromptError::InvalidVariable);
        }
        for (name, value) in &inputs {
            let definition = self
                .variables
                .get(name)
                .ok_or(PromptError::InvalidVariable)?;
            if value.text.len() > definition.max_bytes
                || (definition.location == PromptLocation::System
                    && value.trust != PromptTrust::TrustedApplication)
            {
                return Err(PromptError::InvalidVariable);
            }
            if matches!(
                value.classification,
                DataClassification::Confidential | DataClassification::Restricted
            ) {
                return Err(PromptError::RestrictedData);
            }
        }
        Ok(vec![
            ChatMessage {
                role: ChatRole::System,
                content: render_template(&self.system_template, &inputs)?,
            },
            ChatMessage {
                role: ChatRole::User,
                content: render_template(&self.user_template, &inputs)?,
            },
        ])
    }
}

/// Application-owned prompt catalog; versions are immutable and activation is explicit.
#[derive(Default)]
pub struct PromptCatalog {
    versions: BTreeMap<(String, String), PromptTemplate>,
    active: BTreeMap<String, String>,
}

impl PromptCatalog {
    /// Registers a new immutable version and optionally makes it active.
    pub fn register(
        &mut self,
        template: PromptTemplate,
        activate: bool,
    ) -> Result<(), PromptError> {
        let key = (template.id.clone(), template.version.clone());
        if self.versions.contains_key(&key) {
            return Err(PromptError::VersionConflict);
        }
        if activate {
            self.active
                .insert(template.id.clone(), template.version.clone());
        }
        self.versions.insert(key, template);
        Ok(())
    }

    /// Changes active version to an existing version, including rollback.
    pub fn activate(&mut self, id: &str, version: &str) -> Result<(), PromptError> {
        if !self
            .versions
            .contains_key(&(id.to_owned(), version.to_owned()))
        {
            return Err(PromptError::VersionConflict);
        }
        self.active.insert(id.to_owned(), version.to_owned());
        Ok(())
    }

    /// Gets an immutable version by explicit version ID.
    pub fn get(&self, id: &str, version: &str) -> Option<&PromptTemplate> {
        self.versions.get(&(id.to_owned(), version.to_owned()))
    }

    /// Gets the currently active version for one prompt ID.
    pub fn active(&self, id: &str) -> Option<&PromptTemplate> {
        let version = self.active.get(id)?;
        self.get(id, version)
    }
}

fn placeholders(template: &str) -> Result<Vec<String>, PromptError> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        rest = &rest[start + 2..];
        let end = rest.find('}').ok_or(PromptError::InvalidDefinition)?;
        let name = &rest[..end];
        if !valid_id(name) {
            return Err(PromptError::InvalidDefinition);
        }
        names.push(name.to_owned());
        rest = &rest[end + 1..];
    }
    Ok(names)
}

fn render_template(
    template: &str,
    inputs: &BTreeMap<String, PromptValue>,
) -> Result<String, PromptError> {
    let mut rendered = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        rendered.push_str(&rest[..start]);
        rest = &rest[start + 2..];
        let end = rest.find('}').ok_or(PromptError::InvalidDefinition)?;
        let value = inputs
            .get(&rest[..end])
            .ok_or(PromptError::InvalidVariable)?;
        rendered.push_str(&value.text);
        rest = &rest[end + 1..];
    }
    rendered.push_str(rest);
    Ok(rendered)
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

fn valid_locale(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 35
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-".contains(&b))
}
