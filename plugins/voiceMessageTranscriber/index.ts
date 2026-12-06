const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

const CACHE_KEY = "whisperCache";

const settings = definePluginSettings({
    embed: {
        type: OptionType.BOOLEAN,
        description: "Display transcription directly in the voice message attachment instead of a modal.",
        default: false,
        restartNeeded: false,
    },
    maintainHorizontal: {
        type: OptionType.BOOLEAN,
        description: "Maintain horizontal size for the embedded transcription box and expand vertically.",
        default: false,
        restartNeeded: false,
    },
    selectedModel: {
        type: OptionType.SELECT,
        description: "Model size.",
        options: [
            { label: "Tiny (Fastest, lowest accuracy)", value: "onnx-community/whisper-tiny" },
            { label: "Base (Recommended)", value: "onnx-community/whisper-base", default: true },
            { label: "Small", value: "onnx-community/whisper-small" },
            { label: "Large v3 Turbo (Best accuracy, GPU recommended)", value: "onnx-community/whisper-large-v3-turbo" },
        ],
        restartNeeded: false,
    },
    useGpu: {
        type: OptionType.BOOLEAN,
        description: "Run the model on your GPU (WebGPU) when supported. Much faster, and makes the larger models usable. Falls back to CPU if unavailable.",
        default: true,
        restartNeeded: false,
    },
    quantized: {
        type: OptionType.BOOLEAN,
        description: "Use quantized models when running on CPU (smaller size, slight quality loss).",
        default: true,
        restartNeeded: false,
    },
    deleteModalFiles: {
        type: OptionType.COMPONENT,
        description: "Delete cached files from storage.",
        render(): Equicord.UiNode {
            return { type: "button", id: "vmt-clear-cache", label: "Delete Cached Model Files", variant: "danger", action: "clear" };
        },
        onAction(action: string) {
            if (action === "clear") {
                storage.set(CACHE_KEY, {});
                native.showToast?.("Cleared cached Whisper transcription files.");
            }
        },
    },
});

definePlugin({
    name: "VoiceMessageTranscriber",
    description: "On-device transcriptions for voice messages powered by Whisper",
    tags: ["Chat", "Media", "Utility", "Voice"],
    authors: [
        { name: "sunnie", id: "406028027768733696" },
        { name: "_.tt", id: "497966466617049089" },
    ],
    settings,
});
