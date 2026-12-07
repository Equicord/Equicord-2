import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, stores, messages, audio, ui, native } = equicord;

const IS_VOICE_MESSAGE = 1 << 13;
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];

interface ActiveBackgroundVoice {
    url: string;
    channelId?: string;
    speed: number;
    paused: boolean;
    player: ReturnType<typeof audio.createPlayer>;
}

let lastVoiceUrl: string | null = null;
let lastVoiceChannelId: string | undefined;
let active: ActiveBackgroundVoice | null = null;
let unregHeaderBar: (() => void) | null = null;
let unregContextMenu: (() => void) | null = null;
let unregPopover: (() => void) | null = null;

function findVoiceUrl(msg: Record<string, any> | undefined): string | null {
    if (!msg || !Array.isArray(msg.attachments)) return null;
    const att = msg.attachments.find((a: any) =>
        String(a?.content_type ?? "").startsWith("audio/") ||
        Boolean(a?.waveform) ||
        Boolean(a?.duration_secs) ||
        (Number(msg.flags ?? 0) & IS_VOICE_MESSAGE) !== 0);
    return typeof att?.url === "string" ? att.url : null;
}

function updateHeaderButton(): void {
    if (!active) {
        ui.headerBar.update("voice-messages-in-background", {
            icon: "icons/Microphone.svg",
            tooltip: "Voice Messages In-Background (idle)",
            active: false,
            color: "default",
        });
        return;
    }
    const ch = active.channelId ? stores.channel(active.channelId) : undefined;
    const chLabel = ch?.name ? `#${ch.name}` : "Voice message";
    ui.headerBar.update("voice-messages-in-background", {
        icon: active.paused ? "icons/Play.svg" : "icons/Pause.svg",
        tooltip: `${active.paused ? "Resume" : "Pause"} background voice (${chLabel} · ${active.speed}x)`,
        active: !active.paused,
        color: active.paused ? "default" : "brand",
    });
}

function stopPlayback(): void {
    if (!active) return;
    try {
        active.player.stop();
        active.player.delete();
    } catch {
        // ignore cleanup errors
    }
    active = null;
    updateHeaderButton();
}

function startPlayback(url: string, channelId?: string, speed = 1): void {
    stopPlayback();
    const player = audio.createPlayer(url, { volume: 1.0, speed, persistent: true });
    player.play();
    active = { url, channelId, speed, paused: false, player };
    lastVoiceUrl = url;
    lastVoiceChannelId = channelId;
    updateHeaderButton();
}

function togglePlayback(): void {
    if (!active) {
        if (lastVoiceUrl) {
            startPlayback(lastVoiceUrl, lastVoiceChannelId);
            native.showToast?.("Playing latest voice message in background", "info");
        } else {
            native.showToast?.("No voice message loaded for background playback", "info");
        }
        return;
    }
    if (active.paused) {
        active.player.play();
        active.paused = false;
    } else {
        active.player.stop();
        active.paused = true;
    }
    updateHeaderButton();
}

function setSpeed(nextSpeed: number): void {
    if (!active) return;
    active.speed = nextSpeed;
    active.player.setSpeed(nextSpeed);
    updateHeaderButton();
}

definePlugin({
    name: "VoiceMessagesInBackground",
    description: "Keeps voice messages playing across chats with a synchronized mini player.",
    tags: ["Voice", "Media", "Chat"],
    authors: [{ name: "ELJoOker", id: "605894319408283678" }],

    start() {
        unregHeaderBar = ui.headerBar.add("voice-messages-in-background", {
            icon: "icons/Microphone.svg",
            tooltip: "Voice Messages In-Background (idle)",
            active: false,
            color: "default",
            onClick() {
                togglePlayback();
            },
        });

        const onPlayMessage = async (event: Equicord.UiClickEvent) => {
            const msg = await getContextMessage(event);
            const url = findVoiceUrl(msg);
            if (!url) {
                native.showToast?.("VoiceMessagesInBackground: no voice attachment on this message.", "info");
                return;
            }
            startPlayback(url, event.channelId ?? msg?.channel_id, active?.speed ?? 1);
            native.showToast?.("Playing voice message in background", "success");
        };

        unregContextMenu = ui.contextMenus.add("message", {
            id: "vc-vmib-play",
            label: "Play Voice Message in Background",
            icon: "icons/Waveform.svg",
            onClick: onPlayMessage,
        });

        unregPopover = ui.messagePopover.add("vmib-play", {
            icon: "icons/Waveform.svg",
            tooltip: "Play Voice Message in Background",
            color: "default",
            onClick: onPlayMessage,
        });
    },

    stop() {
        stopPlayback();
        unregHeaderBar?.();
        unregHeaderBar = null;
        unregContextMenu?.();
        unregContextMenu = null;
        unregPopover?.();
        unregPopover = null;
        lastVoiceUrl = null;
        lastVoiceChannelId = undefined;
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const url = findVoiceUrl(data);
            if (url) {
                lastVoiceUrl = url;
                lastVoiceChannelId = typeof data?.channel_id === "string" ? data.channel_id : undefined;
            }
        },
    },

    commands: [
        {
            name: "playvoice",
            description: "Play or control a voice message in the background",
            usage: "/playvoice [messageId | pause | stop | speed <0.5..2>]",
            execute(ctx) {
                const sub = (ctx.args[0] ?? "").toLowerCase();
                if (sub === "stop") {
                    stopPlayback();
                    messages.sendBotMessage(ctx.channelId, "Stopped background voice playback.");
                    return { cancel: true };
                }
                if (sub === "pause" || sub === "toggle") {
                    togglePlayback();
                    messages.sendBotMessage(ctx.channelId, active?.paused ? "Paused background voice playback." : "Resumed background voice playback.");
                    return { cancel: true };
                }
                if (sub === "speed") {
                    const parsed = Number(ctx.args[1]);
                    const nextSpeed = Number.isFinite(parsed) && parsed > 0
                        ? parsed
                        : SPEEDS[(SPEEDS.indexOf(active?.speed ?? 1) + 1) % SPEEDS.length];
                    setSpeed(nextSpeed);
                    messages.sendBotMessage(ctx.channelId, `Voice playback speed set to ${nextSpeed}x.`);
                    return { cancel: true };
                }
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m => Boolean(findVoiceUrl(m)));
                const url = findVoiceUrl(msg) || lastVoiceUrl;
                if (!url) {
                    messages.sendBotMessage(ctx.channelId, "No voice message attachment found to play.");
                    return { cancel: true };
                }
                startPlayback(url, ctx.channelId, active?.speed ?? 1);
                messages.sendBotMessage(ctx.channelId, `Playing voice message in background: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
