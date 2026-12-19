use async_trait::async_trait;
use axvora_ai::{
    AudioInput, CompletionModel, CompletionRequest, CompletionResponse, GeneratedImage,
    ImageGenerationModel, ImageGenerationRequest, ImageGenerationResponse, ImageInput, ImageSize,
    ModelCapabilities, ModelCapability, ModelError, ModelId, ModelInfo, ProviderId, RankedDocument,
    RequestControl, RerankDocument, RerankRequest, RerankResponse, RerankingModel, SpeechFormat,
    SpeechRequest, SpeechResponse, SpeechSynthesisModel, TranscriptionModel, TranscriptionRequest,
    TranscriptionResponse, VisionModel, VisionRequest, VisionResponse,
};

fn info(capability: ModelCapability) -> ModelInfo {
    let mut capabilities = ModelCapabilities::default();
    match capability {
        ModelCapability::Completion => capabilities.completion = true,
        ModelCapability::Reranking => capabilities.reranking = true,
        ModelCapability::Vision => capabilities.vision = true,
        ModelCapability::AudioTranscription => capabilities.audio_transcription = true,
        ModelCapability::SpeechSynthesis => capabilities.speech_synthesis = true,
        ModelCapability::ImageGeneration => capabilities.image_generation = true,
        _ => {}
    }
    ModelInfo {
        id: ModelId::new("fixture.model").unwrap_or_else(|error| panic!("valid id: {error}")),
        provider: ProviderId::new("fixture").unwrap_or_else(|error| panic!("valid id: {error}")),
        capabilities: ModelCapabilities {
            max_output_tokens: Some(64),
            ..capabilities
        },
    }
}

#[test]
fn each_non_chat_operation_has_an_independent_capability_contract() {
    fn assert_object_safe<T: ?Sized>() {}
    assert_object_safe::<dyn CompletionModel>();
    assert_object_safe::<dyn RerankingModel>();
    assert_object_safe::<dyn VisionModel>();
    assert_object_safe::<dyn TranscriptionModel>();
    assert_object_safe::<dyn SpeechSynthesisModel>();
    assert_object_safe::<dyn ImageGenerationModel>();
    let operations = [
        ModelCapability::Completion,
        ModelCapability::Reranking,
        ModelCapability::Vision,
        ModelCapability::AudioTranscription,
        ModelCapability::SpeechSynthesis,
        ModelCapability::ImageGeneration,
    ];
    for capability in operations {
        let model = info(capability);
        assert!(model.capabilities.require(&model.id, capability).is_ok());
        assert_eq!(
            model.capabilities.require(&model.id, ModelCapability::Chat),
            Err(ModelError::UnsupportedCapability {
                model: model.id.clone(),
                capability: ModelCapability::Chat,
            })
        );
    }
}

#[test]
fn multimodal_request_constructors_enforce_payload_and_shape_bounds() {
    assert!(
        CompletionRequest::new(
            "summarize the contract".to_owned(),
            Some(128),
            axvora_ai::ResponseFormat::Text,
            RequestControl::default(),
        )
        .is_ok()
    );
    assert!(
        CompletionRequest::new(
            String::new(),
            None,
            axvora_ai::ResponseFormat::Text,
            RequestControl::default(),
        )
        .is_err()
    );
    assert!(
        CompletionRequest::new(
            "prompt".into(),
            Some(u32::MAX),
            axvora_ai::ResponseFormat::Text,
            RequestControl::default(),
        )
        .is_err()
    );
    let bounded_completion = CompletionRequest::new(
        "prompt".into(),
        Some(64),
        axvora_ai::ResponseFormat::Text,
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(
        bounded_completion
            .validate_for(&info(ModelCapability::Completion))
            .is_ok()
    );
    assert!(matches!(
        bounded_completion.validate_for(&info(ModelCapability::Vision)),
        Err(ModelError::UnsupportedCapability { .. })
    ));
    let low_limit_model = ModelInfo {
        capabilities: ModelCapabilities {
            completion: true,
            max_output_tokens: Some(32),
            ..ModelCapabilities::default()
        },
        ..info(ModelCapability::Completion)
    };
    assert!(matches!(
        bounded_completion.validate_for(&low_limit_model),
        Err(ModelError::InvalidCapabilityRequest { .. })
    ));

    let document = RerankDocument {
        id: "contract-1".to_owned(),
        text: "synthetic contract terms".to_owned(),
    };
    assert!(
        RerankRequest::new(
            "termination clause".to_owned(),
            vec![document],
            Some(1),
            RequestControl::default(),
        )
        .is_ok()
    );
    assert!(
        RerankRequest::new("query".to_owned(), vec![], None, RequestControl::default(),).is_err()
    );
    let rerank_request = RerankRequest::new(
        "query".into(),
        vec![RerankDocument {
            id: "candidate".into(),
            text: "text".into(),
        }],
        Some(1),
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    let unknown_result = RerankResponse::new(vec![
        RankedDocument::new("not-submitted", 0.9).unwrap_or_else(|error| panic!("result: {error}")),
    ])
    .unwrap_or_else(|error| panic!("response: {error}"));
    assert!(unknown_result.validate_for(&rerank_request).is_err());

    let image = ImageInput::new("image/png", vec![1, 2, 3])
        .unwrap_or_else(|error| panic!("image: {error}"));
    assert!(
        VisionRequest::new(
            "read the visible date".to_owned(),
            vec![image],
            Some(256),
            RequestControl::default(),
        )
        .is_ok()
    );
    assert!(ImageInput::new("image/svg+xml", vec![1]).is_err());

    let audio = AudioInput::new("audio/wav", vec![4, 5, 6])
        .unwrap_or_else(|error| panic!("audio: {error}"));
    assert!(
        TranscriptionRequest::new(audio, Some("de-DE".to_owned()), RequestControl::default(),)
            .is_ok()
    );
    assert!(
        TranscriptionRequest::new(
            AudioInput::new("audio/wav", vec![1]).unwrap_or_else(|error| panic!("audio: {error}")),
            Some("invalid language tag!".to_owned()),
            RequestControl::default(),
        )
        .is_err()
    );
    assert!(
        TranscriptionRequest::new(
            AudioInput::new("audio/wav", vec![1]).unwrap_or_else(|error| panic!("audio: {error}")),
            Some("de--DE".into()),
            RequestControl::default(),
        )
        .is_err()
    );

    assert!(
        SpeechRequest::new(
            "Guten Tag".to_owned(),
            Some("voice.de".to_owned()),
            SpeechFormat::Mp3,
            RequestControl::default(),
        )
        .is_ok()
    );
    assert!(
        ImageGenerationRequest::new(
            "synthetic blue geometric cover".to_owned(),
            ImageSize {
                width: 1024,
                height: 1024,
            },
            2,
            RequestControl::default(),
        )
        .is_ok()
    );
    assert!(
        ImageGenerationRequest::new(
            "prompt".to_owned(),
            ImageSize {
                width: 0,
                height: 1024,
            },
            1,
            RequestControl::default(),
        )
        .is_err()
    );

    assert!(RankedDocument::new("contract-1", f32::NAN).is_err());
    assert!(
        RerankResponse::new(vec![
            RankedDocument::new("contract-1", 0.9)
                .unwrap_or_else(|error| panic!("valid ranked result: {error}")),
            RankedDocument::new("contract-1", 0.8)
                .unwrap_or_else(|error| panic!("valid ranked result: {error}")),
        ])
        .is_err()
    );
    assert!(SpeechResponse::new(vec![1, 2, 3], "audio/mpeg").is_ok());
    assert!(SpeechResponse::new(vec![], "audio/mpeg").is_err());
    let image = GeneratedImage::new("image/png", vec![7, 8, 9])
        .unwrap_or_else(|error| panic!("valid generated image: {error}"));
    assert!(ImageGenerationResponse::new(vec![image]).is_ok());
    assert!(CompletionResponse::new(String::new(), None, None).is_err());
    assert!(VisionResponse::new("x".repeat(1_048_577), None).is_err());
    assert!(TranscriptionResponse::new("text".into(), Some("en-1".into())).is_err());
    assert!(TranscriptionResponse::new("text".into(), Some("de-DE".into())).is_ok());
}

struct FixtureModel {
    info: ModelInfo,
}

impl FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    fn all_capabilities() -> Self {
        Self {
            info: ModelInfo {
                id: ModelId::new("fixture.model")
                    .unwrap_or_else(|error| panic!("valid model ID: {error}")),
                provider: ProviderId::new("fixture")
                    .unwrap_or_else(|error| panic!("valid provider ID: {error}")),
                capabilities: ModelCapabilities {
                    completion: true,
                    reranking: true,
                    vision: true,
                    audio_transcription: true,
                    speech_synthesis: true,
                    image_generation: true,
                    max_output_tokens: Some(128),
                    ..ModelCapabilities::default()
                },
            },
        }
    }
}

#[async_trait]
impl CompletionModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn complete_text(
        &self,
        request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        request.validate_for(CompletionModel::info(self))?;
        CompletionResponse::new("fixture completion".to_owned(), None, None)
    }
}

#[async_trait]
impl RerankingModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn rerank(&self, request: RerankRequest) -> Result<RerankResponse, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, ModelCapability::Reranking)?;
        let results = request
            .documents()
            .iter()
            .map(|document| RankedDocument::new(document.id.clone(), 1.0))
            .collect::<Result<Vec<_>, _>>()?;
        let response = RerankResponse::new(results)?;
        response.validate_for(&request)?;
        Ok(response)
    }
}

#[async_trait]
impl VisionModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn analyze(&self, request: VisionRequest) -> Result<VisionResponse, ModelError> {
        request.validate_for(VisionModel::info(self))?;
        VisionResponse::new("fixture vision".to_owned(), None)
    }
}

#[async_trait]
impl TranscriptionModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn transcribe(
        &self,
        request: TranscriptionRequest,
    ) -> Result<TranscriptionResponse, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, ModelCapability::AudioTranscription)?;
        let _ = request.audio();
        TranscriptionResponse::new(
            "fixture transcript".to_owned(),
            request.language().map(str::to_owned),
        )
    }
}

#[async_trait]
impl SpeechSynthesisModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn synthesize(&self, request: SpeechRequest) -> Result<SpeechResponse, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, ModelCapability::SpeechSynthesis)?;
        let _ = request.text();
        SpeechResponse::new(vec![1, 2, 3], "audio/mpeg")
    }
}

#[async_trait]
impl ImageGenerationModel for FixtureModel {
    fn info(&self) -> &ModelInfo {
        &self.info
    }

    async fn generate_images(
        &self,
        request: ImageGenerationRequest,
    ) -> Result<ImageGenerationResponse, ModelError> {
        self.info
            .capabilities
            .require(&self.info.id, ModelCapability::ImageGeneration)?;
        let _ = request.size();
        let images = (0..request.count())
            .map(|_| GeneratedImage::new("image/png", vec![1, 2, 3]))
            .collect::<Result<Vec<_>, _>>()?;
        ImageGenerationResponse::new(images)
    }
}

#[tokio::test]
async fn deterministic_fixture_calls_each_operation_only_when_metadata_allows_it() {
    let model = FixtureModel::all_capabilities();
    assert!(FixtureModel::info(&model).capabilities.completion);
    assert!(
        model
            .complete_text(
                CompletionRequest::new(
                    "prompt".into(),
                    Some(64),
                    axvora_ai::ResponseFormat::Text,
                    RequestControl::default(),
                )
                .unwrap_or_else(|error| panic!("request: {error}")),
            )
            .await
            .is_ok()
    );

    let request = RerankRequest::new(
        "query".into(),
        vec![RerankDocument {
            id: "candidate".into(),
            text: "document".into(),
        }],
        Some(1),
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(model.rerank(request).await.is_ok());

    let image =
        ImageInput::new("image/png", vec![1]).unwrap_or_else(|error| panic!("image: {error}"));
    let request = VisionRequest::new(
        "describe".into(),
        vec![image],
        Some(64),
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(model.analyze(request).await.is_ok());

    let audio =
        AudioInput::new("audio/wav", vec![1]).unwrap_or_else(|error| panic!("audio: {error}"));
    let request = TranscriptionRequest::new(audio, Some("de-DE".into()), RequestControl::default())
        .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(model.transcribe(request).await.is_ok());

    let request = SpeechRequest::new(
        "Hallo".into(),
        None,
        SpeechFormat::Mp3,
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(model.synthesize(request).await.is_ok());

    let request = ImageGenerationRequest::new(
        "cover".into(),
        ImageSize {
            width: 512,
            height: 512,
        },
        1,
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert!(model.generate_images(request).await.is_ok());

    let mut unsupported = FixtureModel::all_capabilities();
    unsupported.info.capabilities.completion = false;
    let request = CompletionRequest::new(
        "prompt".into(),
        Some(64),
        axvora_ai::ResponseFormat::Text,
        RequestControl::default(),
    )
    .unwrap_or_else(|error| panic!("request: {error}"));
    assert_eq!(
        unsupported.complete_text(request).await,
        Err(ModelError::UnsupportedCapability {
            model: unsupported.info.id.clone(),
            capability: ModelCapability::Completion,
        })
    );
}
