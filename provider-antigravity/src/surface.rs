/// Inputs published by the stream function for ACP prompt blocks. The tests
/// in `prompt.rs` hold this list to the output of `render_prompt`.
pub const INPUTS: &[llm_router::types::inputs::InputMapping] = {
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    &[
        InputMapping::new("acp", InputKind::Text, InputTransport::Inline),
        InputMapping::new("acp", InputKind::Image, InputTransport::Inline),
    ]
};
