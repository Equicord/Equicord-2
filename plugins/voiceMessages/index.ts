import { playAudio } from "@api/AudioPlayer";
import { addContextMenuItem } from "@api/ContextMenu";
import { pickFiles } from "@api/Files";
import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { canStartVoiceRecording, toggleVoiceRecording } from "@api/VoiceRecording";
import { readClipboard } from "@utils/clipboard";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { refreshLocale, t } from "./i18n";

const settings = definePluginSettings({
    noiseSuppression: {
        type: OptionType.BOOLEAN,
        get description() { return t("Noise Suppression"); },
        default: true,
    },
    echoCancellation: {
        type: OptionType.BOOLEAN,
        get description() { return t("Echo Cancellation"); },
        default: true,
    },
    recordShortcut: {
        type: OptionType.STRING,
        get description() { return t("Shortcut that starts Discord's voice message recorder in the open chat, or stops it to preview, for example Ctrl+Shift+R"); },
        default: "",
    },
});

// Phoenix records, previews and sends. The shortcut only runs its own command.
function handleRecordShortcut(event: KeyboardEvent) {
    const shortcut = settings.store.recordShortcut.trim().toLowerCase();
    if (!shortcut || event.repeat || !canStartVoiceRecording()) return;
    const parts = shortcut.split("+").map(key => key.trim());
    const key = parts.pop();
    if (!key || key !== event.key.toLowerCase() || parts.some(part => !["ctrl", "shift", "alt", "meta"].includes(part))) return;
    if (parts.includes("ctrl") !== event.ctrlKey || parts.includes("shift") !== event.shiftKey
        || parts.includes("alt") !== event.altKey || parts.includes("meta") !== event.metaKey) return;
    const channelId = SelectedChannelStore.getChannelId();
    if (channelId) toggleVoiceRecording(channelId);
}

const AUDIO_URL_RE = /^https?:\/\/\S+\.(ogg|opus|mp3|wav|m4a|webm)(\?\S*)?$/i;
let generation = 0;

function canSendRecording(channel: ReturnType<typeof ChannelStore.getChannel>): boolean {
    if (!channel) return false;
    if (!channel.guild_id) return channel.type === 1 || channel.type === 3;
    const thread = channel.type === 10 || channel.type === 11 || channel.type === 12;
    const send = thread ? PermissionsBits.SEND_MESSAGES_IN_THREADS : PermissionsBits.SEND_MESSAGES;
    const required = PermissionsBits.VIEW_CHANNEL | PermissionsBits.SEND_VOICE_MESSAGES | send;
    return PermissionStore.can(required, channel)
        && (channel.type !== 12 || ChannelStore.isThreadMember(channel.id) || PermissionStore.can(PermissionsBits.MANAGE_THREADS, channel));
}

let removeMenu: (() => void) | null = null;
let removeLocale: (() => void) | undefined;
let previewPlayer: Equicord.AudioPlayer | null = null;
let activePreviewModal: Equicord.CustomModalHandle | null = null;

function stopPreview(): void {
    if (!previewPlayer) return;
    try {
        previewPlayer.stop();
        previewPlayer.delete();
    } catch {
        // ignore cleanup errors
    }
    previewPlayer = null;
}

function previewAudioUrl(url: string): void {
    stopPreview();
    if (!url.startsWith("https://")) {
        showToast?.(t("Only HTTPS audio links can be previewed."), "warning");
        return;
    }
    previewPlayer = playAudio(url);
    showToast?.(t("Playing audio preview."), "info");
}

definePlugin({
    name: "VoiceMessages",
    description: "Send an Ogg Opus file as a voice message from the attachment menu.",
    tags: ["Voice"],
    authors: [Devs.Ven, Devs.Vap, Devs.Nickyux],
    isVencord: true,
    isModified: true,
    settings,

    start() {
        refreshLocale();
        removeLocale = equicord.userSettings.onChange(refreshLocale);
        addKeyListener("keydown", handleRecordShortcut, { passive: true });
        removeMenu = addContextMenuItem("channel-attach", {
            icon: "icons/Microphone.svg",
            id: "vc-send-vmsg",
            label: t("Send Voice Message"),
            render({ channelId }) {
                const ch = channelId ? ChannelStore.getChannel(channelId) : undefined;
                return canSendRecording(ch) ? { label: t("Send Voice Message") } : null;
            },
            onClick(event) {
                const channelId = event.channelId;
                const userId = UserStore.getCurrentUser()?.id;
                const mainChannelId = SelectedChannelStore.getChannelId();
                if (!channelId || !userId || !mainChannelId) return;
                const readSidebarMount = () => {
                    const composer = equicord.native.getComposerState?.(channelId, true);
                    if (composer?.pane === "sidebar" && composer.channelId === channelId) return composer.sidebarMount;
                };
                const sidebar = channelId !== mainChannelId;
                const sidebarMount = sidebar ? readSidebarMount() : undefined;
                if (sidebar && !sidebarMount) return;
                const targetMounted = () => SelectedChannelStore.getChannelId() === mainChannelId
                    && (!sidebar || readSidebarMount() === sidebarMount);
                const channel = ChannelStore.getChannel(channelId);
                if (!targetMounted() || !canSendRecording(channel)) return;
                const chLabel = channel?.name ? `#${channel.name}` : channelId;
                const clip = (readClipboard?.() || "").trim();
                const isAudioUrl = AUDIO_URL_RE.test(clip);
                activePreviewModal?.close();
                activePreviewModal = null;
                stopPreview();
                const token = ++generation;
                const current = () => generation === token && targetMounted()
                    && UserStore.getCurrentUser()?.id === userId;
                const canContinue = () => {
                    if (!current()) return false;
                    if (canSendRecording(ChannelStore.getChannel(channelId))) return true;
                    showToast?.(t("You can no longer send voice messages in this channel."), "danger");
                    return false;
                };
                let picked: Uint8Array | undefined;
                const sendActions = (): Equicord.CustomModalFooterButton[] => [
                    { label: t("Choose File"), action: "choose" },
                    { label: t("Send"), variant: "primary", action: "send" },
                ];
                let busy = false;
                const modal = openModal({
                    title: t("Voice Message") + " · " + chLabel,
                    size: "sm",
                    body: { type: "text", text: isAudioUrl ? t("Clipboard link: {0}", clip) : t("Choose an Ogg Opus recording.") },
                    footer: [
                        ...(isAudioUrl ? [{ label: t("Preview Link"), action: "preview" }, { label: t("Send Link"), action: "link" }] : []),
                        { label: t("Choose File"), action: "choose" },
                    ],
                    async onAction(action) {
                        if (!current() || busy) return;
                        if (!picked && isAudioUrl && action === "preview") return previewAudioUrl(clip);
                        if (!picked && isAudioUrl && action === "link") {
                            if (!canContinue()) return;
                            busy = true;
                            try {
                                const sent = await RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: clip } });
                                if (!sent.ok) throw new Error();
                                if (current()) {
                                    showToast?.(t("Audio link sent to {0}.", chLabel), "success");
                                    modal.close();
                                }
                            } catch {
                                if (current()) showToast?.(t("Could not send the audio link."), "danger");
                            } finally {
                                busy = false;
                            }
                            return;
                        }
                        if (action === "choose") {
                            stopPreview();
                            busy = true;
                            try {
                                const file = (await pickFiles({ accept: ".ogg,.opus" }))?.[0];
                                if (!file || !current()) return;
                                const { bytes, name } = file;
                                if (bytes.length === 0 || bytes.length > 32 * 1024 * 1024) throw new Error();
                                const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
                                const decoder = new TextDecoder();
                                let skip = 0;
                                let serial = 0;
                                let samples = 0;
                                for (let offset = 0; offset < bytes.length;) {
                                    if (decoder.decode(bytes.subarray(offset, offset + 4)) !== "OggS" || bytes[offset + 4] !== 0) throw new Error();
                                    const segments = view.getUint8(offset + 26);
                                    const body = offset + 27 + segments;
                                    let end = body;
                                    for (let i = offset + 27; i < body; i++) end += view.getUint8(i);
                                    if (end > bytes.length) throw new Error();
                                    if (offset === 0) {
                                        if (end - body < 19 || decoder.decode(bytes.subarray(body, body + 8)) !== "OpusHead") throw new Error();
                                        skip = view.getUint16(body + 10, true);
                                        serial = view.getUint32(offset + 14, true);
                                    }
                                    if (view.getUint32(offset + 14, true) !== serial) throw new Error();
                                    if (end === bytes.length && (bytes[offset + 5] & 4)) {
                                        samples = Number(view.getBigUint64(offset + 6, true)) - skip;
                                    }
                                    offset = end;
                                }
                                if (!Number.isSafeInteger(samples) || samples <= 0) throw new Error();
                                const duration = samples / 48000;
                                picked = bytes;
                                modal.update({
                                    body: { type: "text", text: name + " (" + duration.toFixed(1) + " s)" },
                                    footer: sendActions(),
                                });
                            } catch {
                                if (current()) showToast?.(t("Choose a complete Ogg Opus file up to 32 MiB."), "danger");
                            } finally {
                                busy = false;
                            }
                            return;
                        }
                        if (action !== "send" || !picked) return;
                        if (!canContinue()) return;
                        const analyze = equicord.audio.analyzeVoiceMessage;
                        if (!equicord.native.canAnalyzeVoiceMessage?.() || !analyze) {
                            showToast?.(t("Voice message analysis requires FFmpeg."), "danger");
                            return;
                        }
                        const bytes = picked;
                        const filename = "voice-message.ogg";
                        const path = "/channels/" + channelId;
                        busy = true;
                        modal.update({ footer: [{ label: t("Analyzing"), action, disabled: true }] });
                        let analyzing = true;
                        try {
                            const { durationSeconds, waveform } = await analyze(bytes);
                            if (!canContinue()) return;
                            if (!waveform || !Number.isFinite(durationSeconds) || durationSeconds <= 0) throw new Error();
                            analyzing = false;
                            modal.update({ footer: [{ label: t("Uploading"), action, disabled: true }] });
                            const reservation = await RestAPI.post({
                                url: path + "/attachments",
                                body: { files: [{ id: "0", filename, file_size: bytes.length, original_content_type: "audio/ogg" }] },
                            });
                            if (!canContinue()) return;
                            const slot = reservation.body?.attachments?.[0];
                            if (!reservation.ok || !slot?.upload_url || !slot.upload_filename) throw new Error();
                            const uploaded = await fetch(slot.upload_url, { method: "PUT", body: bytes });
                            if (!canContinue()) return;
                            if (!uploaded.ok) throw new Error();
                            const sent = await RestAPI.post({
                                url: path + "/messages",
                                body: {
                                    flags: 1 << 13, content: "",
                                    attachments: [{ id: "0", filename, uploaded_filename: slot.upload_filename, duration_secs: durationSeconds, waveform }],
                                },
                            });
                            if (!sent.ok) throw new Error();
                            if (current()) modal.close();
                        } catch {
                            if (current()) showToast?.(analyzing ? t("Could not analyze the recording. Try again or choose another file.") : t("Could not send the voice message."), "danger");
                        } finally {
                            busy = false;
                            if (generation === token) modal.update({ footer: sendActions() });
                        }
                    },
                    onClose() {
                        if (token !== generation) return;
                        generation++;
                        activePreviewModal = null;
                        stopPreview();
                    },
                });
                if (modal.native) activePreviewModal = modal;
            },
        });
    },

    stop() {
        removeKeyListener("keydown", handleRecordShortcut);
        removeLocale?.();
        removeLocale = undefined;
        generation++;
        activePreviewModal?.close();
        activePreviewModal = null;
        stopPreview();
        removeMenu?.();
        removeMenu = null;
    },
    gateway: { READY: refreshLocale },
});
