use async_trait::async_trait;

use crate::{ModelCapability, ModelError, ModelInfo, RequestControl};

use super::{MAX_MEDIA_BYTES, MAX_PROMPT_BYTES, MAX_TEXT_RESPONSE_BYTES};

/// Bounded encoded audio input for transcription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioInput {
    /// Allowlisted audio media type.
    media_type: String,
    /// Encoded audio bytes.
    bytes: Vec<u8>,
}

impl AudioInput {
    /// Creates an audio input with an allowlisted media type and bounded size.
    pub fn new(media_type: impl Into<String>, bytes: Vec<u8>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if !matches!(
            media_type.as_str(),
            "audio/mpeg" | "audio/mp4" | "audio/wav" | "audio/webm"
        ) || bytes.is_empty()
            || bytes.len() > MAX_MEDIA_BYTES
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self { media_type, bytes })
    }

    /// Encoded audio media type.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
    /// Encoded audio bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Audio-to-text transcription request.
#[derive(Clone)]
pub struct TranscriptionRequest {
    /// Encoded source audio.
    audio: AudioInput,
    /// Optional BCP-47 language hint.
    language: Option<String>,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl TranscriptionRequest {
    /// Creates a transcription request with a basic BCP-47 language tag.
    pub fn new(
        audio: AudioInput,
        language: Option<String>,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if language
            .as_ref()
            .is_some_and(|language| !valid_language_tag(language))
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self {
            audio,
            language,
            control,
        })
    }

    /// Encoded audio input.
    pub fn audio(&self) -> &AudioInput {
        &self.audio
    }
    /// Optional validated BCP-47 language tag.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// Result of audio transcription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptionResponse {
    /// Transcribed text.
    text: String,
    /// Language identified by the provider, if available.
    language: Option<String>,
}

impl TranscriptionResponse {
    /// Validates bounded transcript text and optional BCP-47 language metadata.
    pub fn new(text: String, language: Option<String>) -> Result<Self, ModelError> {
        if text.is_empty()
            || text.len() > MAX_TEXT_RESPONSE_BYTES
            || language
                .as_ref()
                .is_some_and(|value| !valid_language_tag(value))
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::AudioTranscription,
            });
        }
        Ok(Self { text, language })
    }

    /// Transcribed text.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Language identified by the provider, if available.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
}

/// A model that transcribes audio into text.
#[async_trait]
pub trait TranscriptionModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Transcribes audio. Implementations must verify `audio_transcription` is advertised.
    async fn transcribe(
        &self,
        request: TranscriptionRequest,
    ) -> Result<TranscriptionResponse, ModelError>;
}

/// Output format for synthesized speech.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpeechFormat {
    /// MPEG audio output.
    Mp3,
    /// WAV audio output.
    Wav,
    /// Opus audio output.
    Opus,
}

/// Text-to-audio speech synthesis request.
#[derive(Clone)]
pub struct SpeechRequest {
    /// Text that will be spoken.
    text: String,
    /// Optional provider-declared voice identifier.
    voice: Option<String>,
    /// Requested output encoding.
    format: SpeechFormat,
    /// Cancellation and monotonic deadline propagated through the gateway.
    control: RequestControl,
}

impl SpeechRequest {
    /// Validates text and the optional provider voice identifier.
    pub fn new(
        text: String,
        voice: Option<String>,
        format: SpeechFormat,
        control: RequestControl,
    ) -> Result<Self, ModelError> {
        if text.is_empty()
            || text.len() > MAX_PROMPT_BYTES
            || voice
                .as_ref()
                .is_some_and(|voice| voice.is_empty() || voice.len() > 128)
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::SpeechSynthesis,
            });
        }
        Ok(Self {
            text,
            voice,
            format,
            control,
        })
    }

    /// Text supplied for speech synthesis.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Provider-declared voice identifier, if configured.
    pub fn voice(&self) -> Option<&str> {
        self.voice.as_deref()
    }
    /// Requested encoded audio format.
    pub fn format(&self) -> SpeechFormat {
        self.format
    }
    /// Request cancellation and deadline controls.
    pub fn control(&self) -> &RequestControl {
        &self.control
    }
}

/// Result of speech synthesis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpeechResponse {
    /// Encoded audio output.
    audio: Vec<u8>,
    /// Provider-reported media type.
    media_type: String,
}

impl SpeechResponse {
    /// Validates bounded audio output and the returned media type.
    pub fn new(audio: Vec<u8>, media_type: impl Into<String>) -> Result<Self, ModelError> {
        let media_type = media_type.into();
        if audio.is_empty()
            || audio.len() > MAX_MEDIA_BYTES
            || !matches!(
                media_type.as_str(),
                "audio/mpeg" | "audio/wav" | "audio/opus"
            )
        {
            return Err(ModelError::InvalidCapabilityRequest {
                capability: ModelCapability::SpeechSynthesis,
            });
        }
        Ok(Self { audio, media_type })
    }

    /// Encoded speech output.
    pub fn audio(&self) -> &[u8] {
        &self.audio
    }
    /// Media type of the encoded output.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
}

/// A model that synthesizes speech from text.
#[async_trait]
pub trait SpeechSynthesisModel: Send + Sync {
    /// Stable model identity and capability metadata.
    fn info(&self) -> &ModelInfo;

    /// Synthesizes speech. Implementations must verify `speech_synthesis` is advertised.
    async fn synthesize(&self, request: SpeechRequest) -> Result<SpeechResponse, ModelError>;
}

fn valid_language_tag(value: &str) -> bool {
    if value.len() > 64 {
        return false;
    }
    let subtags = value.split('-').collect::<Vec<_>>();
    let Some(language) = subtags.first() else {
        return false;
    };
    if !(2..=8).contains(&language.len())
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return false;
    }

    let mut index = 1;
    if language.len() <= 3 {
        let mut extlangs = 0;
        while index < subtags.len()
            && extlangs < 3
            && subtags[index].len() == 3
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
        {
            index += 1;
            extlangs += 1;
        }
    }
    if index < subtags.len()
        && subtags[index].len() == 4
        && subtags[index]
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic())
    {
        index += 1;
    }
    if index < subtags.len()
        && ((subtags[index].len() == 2
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic()))
            || (subtags[index].len() == 3
                && subtags[index].bytes().all(|byte| byte.is_ascii_digit())))
    {
        index += 1;
    }
    while index < subtags.len() {
        let subtag = subtags[index];
        let variant = ((5..=8).contains(&subtag.len())
            || (subtag.len() == 4 && subtag.as_bytes()[0].is_ascii_digit()))
            && subtag.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !variant {
            break;
        }
        index += 1;
    }

    let mut extensions = std::collections::BTreeSet::new();
    while index < subtags.len() && subtags[index].len() == 1 {
        let singleton = subtags[index].as_bytes()[0].to_ascii_lowercase();
        if !singleton.is_ascii_alphanumeric() || singleton == b'x' || !extensions.insert(singleton)
        {
            return false;
        }
        index += 1;
        let start = index;
        while index < subtags.len() && (2..=8).contains(&subtags[index].len()) {
            if !subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
            {
                return false;
            }
            index += 1;
        }
        if start == index {
            return false;
        }
    }
    if index < subtags.len() && subtags[index].eq_ignore_ascii_case("x") {
        index += 1;
        let start = index;
        while index < subtags.len()
            && (1..=8).contains(&subtags[index].len())
            && subtags[index]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
        {
            index += 1;
        }
        return start < index && index == subtags.len();
    }
    index == subtags.len()
}
