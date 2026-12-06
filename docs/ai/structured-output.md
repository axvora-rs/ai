# AI structured output

The optional `ai-structured-output` capability defines a provider-native model
contract and output validator. A model must advertise `StructuredOutput`
before its native method is called. No current vendor adapter implements this
trait, so existing OpenAI-compatible and Ollama chat models remain explicitly
unsupported for native structured output.

`StructuredOutputContract<T>` validates a bounded JSON Schema, raw response
size, JSON syntax, schema, and Rust deserialization. Applications pass business
invariants separately; schema validity does not establish domain validity.
Invalid output can trigger at most three correction calls. Provider errors are
not retried, response contents are omitted from errors, and the previous
response is sent only in a user-role message explicitly treated as untrusted.

Contracts carry immutable name/version metadata. Applications should register
schema versions alongside prompt versions and roll back by selecting the
previous validated version. Completion content and credentials are not logged
by this contract.
