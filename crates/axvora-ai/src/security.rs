//! Provider privacy approvals enforced independently of model output.

use serde::{Deserialize, Serialize};

/// Sensitivity label assigned by trusted application code before routing.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClassification {
    /// Public data approved for explicitly allowed providers.
    Public,
    /// Internal business data.
    Internal,
    /// Sensitive business data requiring explicit provider approval.
    Confidential,
    /// Data that must remain in a locally operated environment.
    Restricted,
}

/// Operator-reviewed data handling approval associated with a provider.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProviderApproval {
    classifications: Vec<DataClassification>,
    local_only: bool,
}

impl ProviderApproval {
    /// Creates an approval for specific classifications and optionally restricts it to local use.
    pub fn new(
        classifications: impl IntoIterator<Item = DataClassification>,
        local_only: bool,
    ) -> Self {
        Self {
            classifications: classifications.into_iter().collect(),
            local_only,
        }
    }

    /// Returns whether this provider may process the classification at its configured locality.
    pub fn permits(&self, classification: DataClassification, local: bool) -> bool {
        self.classifications.contains(&classification) && (!self.local_only || local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_approval_is_explicit_and_local_only_is_enforced() {
        let approval = ProviderApproval::new([DataClassification::Confidential], true);
        assert!(approval.permits(DataClassification::Confidential, true));
        assert!(!approval.permits(DataClassification::Confidential, false));
        assert!(!approval.permits(DataClassification::Public, true));
        assert!(!ProviderApproval::default().permits(DataClassification::Public, true));
    }
}
