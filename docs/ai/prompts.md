# AI prompt templates

Prompt support is optional through `ai-prompts`. `PromptTemplate` versions are
immutable and carry an explicit locale. `PromptCatalog` stores versions,
selects an active version, and supports explicit rollback by activating a
previous version.

Templates render exactly two role-separated messages: a trusted `System`
message and a `User` message. Only values marked `TrustedApplication` may fill
system variables. User and retrieved content remain in the user role; template
substitution does not promote them to instructions. Variable names, presence,
role, classification, and byte bounds are checked before rendering.

Values classified `Confidential` or `Restricted` are rejected. The caller must
assign honest trust and classification labels and must still apply the
configured provider privacy policy. This API does not detect secrets
automatically. Prompt values and rendered prompts do not implement `Debug`.
Template locale is metadata; translation catalogs are application-owned.
