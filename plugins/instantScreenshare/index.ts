import { sendGatewayPayload } from "@api/Gateway";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { definePluginSettings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { addStreamChangeListener, canSetStreamQuality, getStreamOf, setStreamQuality } from "@api/Voice";
import { ChannelStore, PermissionStore, UserStore, VoiceActions, VoiceStateStore, WindowStore } from "@api/Stores";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
import { selfVoiceState, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const SOURCE_KEY = "preferredSource";

const settings = definePluginSettings({
    streamMedia: {
        type: OptionType.COMPONENT,
        description: "Media source to stream (resets to main screen if not found)",
        render(): Equicord.UiNode {
            const current = Storage.get<string>(SOURCE_KEY, "screen:0");
            const presets = [
                { label: "Primary Display (screen:0)", value: "screen:0" },
                { label: "Secondary Display (screen:1)", value: "screen:1" },
                { label: "Active Window (window:0)", value: "window:0" },
                ...(settings.store.includeVideoDevices
                    ? [{ label: "Video Input / Capture Device (camera:0)", value: "camera:0" }]
                    : []),
            ];
            if (current && !presets.some(p => p.value === current)) {
                presets.push({ label: `Custom (${current})`, value: current });
            }
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Media source to stream", description: "Resets to main screen if not found" },
                    {
                        type: "select",
                        id: "source-preset",
                        value: presets.some(p => p.value === current) ? current : "screen:0",
                        options: presets,
                        action: "set-source",
                    },
                    {
                        type: "input",
                        id: "source-id",
                        value: current,
                        placeholder: "screen:0",
                        action: "set-source",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-source" && typeof value === "string") {
                Storage.set(SOURCE_KEY, value.trim() || "screen:0");
            }
        },
    },
    includeVideoDevices: {
        type: OptionType.BOOLEAN,
        description: "Include video input devices (cameras, capture cards) in the source list",
        default: false,
    },
    autoMute: {
        type: OptionType.BOOLEAN,
        description: "Automatically mute your microphone when joining a voice channel",
        default: false,
    },
    autoDeafen: {
        type: OptionType.BOOLEAN,
        description: "Automatically deafen when joining a voice channel (also mutes you)",
        default: false,
    },
    instantScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Enables automatic screenshare feature",
        default: true,
    },
    keybindScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Enable the screenshare shortcut",
        default: false,
    },
    shortcut: {
        type: OptionType.STRING,
        description: "Shortcut to request or stop a stream, for example Ctrl+Shift+S",
        default: "",
    },
    focusDiscord: {
        type: OptionType.BOOLEAN,
        description: "Only start screenshare with keybind when Discord is focused",
        default: true,
    },
    frameRate: {
        type: OptionType.SELECT,
        description: "Frame rate to choose when your stream starts, if Discord offers it",
        options: [
            { label: "Discord default", value: 0, default: true },
            { label: "15 FPS", value: 15 },
            { label: "30 FPS", value: 30 },
            { label: "60 FPS", value: 60 },
        ],
    },
    resolution: {
        type: OptionType.SELECT,
        description: "Resolution to choose when your stream starts, if Discord offers it",
        options: [
            { label: "Discord default", value: -1, default: true },
            { label: "480p", value: 480 },
            { label: "720p", value: 720 },
            { label: "1080p", value: 1080 },
            { label: "1440p", value: 1440 },
            { label: "Source", value: 0 },
        ],
    },
    toolboxManagement: {
        type: OptionType.BOOLEAN,
        description: "Enable/Disable Instant Screenshare",
        default: true,
        hidden: true,
    },
});

let lastChannelId: string | null = null;
let hasStreamed = false;
let removeStreamListener: (() => void) | undefined;

// Apply the preferred quality once, when this account's own stream starts.
function applyPreferredQuality(change: Equicord.StreamChange) {
    if (change.type !== "create" || change.stream.ownerId !== UserStore.getCurrentUser()?.id) return;
    const { frameRate, resolution } = settings.store;
    if ((!frameRate && resolution < 0) || !canSetStreamQuality()) return;
    setStreamQuality(change.stream.channelId, {
        frameRate: frameRate || null,
        resolution: resolution < 0 ? null : resolution,
    });
}

function requestStream(channelId: string, join?: Record<string, any>): void {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || channel.type === 13) return;
    if (channel.type !== 1 && channel.type !== 3 && !PermissionStore.can(PermissionsBits.STREAM, channel)) return;
    if (join) {
        const voice = selfVoiceState?.();
        if (settings.store.autoDeafen && !join.self_deaf && !voice?.deaf) {
            if (!voice || !VoiceActions.toggleSelfDeaf()) return;
        } else if (settings.store.autoMute && !join.self_mute && !join.self_deaf && !voice?.mute && !voice?.deaf) {
            if (!voice || !VoiceActions.toggleSelfMute()) return;
        }
    }
    const guildId = channel.guild_id ?? join?.guild_id;
    const type = guildId ? "guild" : "call";
    sendGatewayPayload(18, {
        type,
        guild_id: guildId ?? null,
        channel_id: channelId,
        preferred_region: null,
    });
    hasStreamed = true;
}

function handleShortcut(event: KeyboardEvent) {
    if (!settings.store.keybindScreenshare || event.repeat || !settings.store.shortcut.trim()) return;
    const parts = settings.store.shortcut.toLowerCase().split("+").map(key => key.trim());
    const key = parts.pop();
    if (!key || key !== event.key.toLowerCase() || parts.some(part => !["ctrl", "shift", "alt", "meta"].includes(part))) return;
    if (parts.includes("ctrl") !== !!event.ctrlKey || parts.includes("shift") !== !!event.shiftKey
        || parts.includes("alt") !== !!event.altKey || parts.includes("meta") !== !!event.metaKey) return;
    if (event.textInputFocused !== false && !event.ctrlKey && !event.metaKey && !event.altKey) return;
    if (settings.store.focusDiscord && !WindowStore.isFocused()) return;
    const me = UserStore.getCurrentUser();
    if (!me?.id) return;
    const channelId = lastChannelId ?? VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id;
    if (!channelId) return;
    const stream = getStreamOf(me.id);
    if (stream) {
        if (stream.channelId === channelId) sendGatewayPayload(19, { stream_key: stream.streamKey });
        return;
    }
    requestStream(channelId);
}

definePlugin({
    name: "InstantScreenshare",
    description: "Request a stream on voice join or by shortcut. Desktop capture is not connected yet.",
    tags: ["Media", "Voice"],
    authors: [Devs.HAHALOSAH, Devs.thororen, EquicordDevs.mart],
    settings,

    toolboxActions: {
        "Instant Screenshare"() {
            settings.store.toolboxManagement = !settings.store.toolboxManagement;
            showToast?.(
                `Instant Screenshare ${settings.store.toolboxManagement ? "Enabled" : "Disabled"}`,
                "success",
            );
        },
    },

    start() {
        addKeyListener("keydown", handleShortcut, { passive: true });
        removeStreamListener = addStreamChangeListener(applyPreferredQuality);
    },

    stop() {
        removeKeyListener("keydown", handleShortcut);
        removeStreamListener?.();
        removeStreamListener = undefined;
        lastChannelId = null;
        hasStreamed = false;
    },

    gateway: {
        READY() {
            lastChannelId = null;
            hasStreamed = false;
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = UserStore.getCurrentUser();
            if (!me?.id || data?.user_id !== me.id) return;

            const channelId: string | null = data.channel_id ?? null;

            if (!channelId) {
                lastChannelId = null;
                hasStreamed = false;
                return;
            }

            if (channelId === lastChannelId && hasStreamed) return;
            lastChannelId = channelId;

            if (!settings.store.instantScreenshare || !settings.store.toolboxManagement || getStreamOf(me.id)) return;
            requestStream(channelId, data);
        },
    },
});
