/** Phoenix's own voice message recorder. Plugins never receive audio. Windows x64. */

export const canStartVoiceRecording = (): boolean => equicord.native.canRecordVoiceMessage?.() ?? false;
export const canStopVoiceRecording = (): boolean => equicord.native.canStopVoiceRecording?.() ?? false;

/** Needs the foreground main window, this chat's focused input and a closed recorder. */
export const startVoiceRecording = equicord.composer.startVoiceRecording.bind(equicord.composer);
/** Opens Phoenix's preview of an active recording. Never sends. */
export const stopVoiceRecording = equicord.composer.stopVoiceRecording.bind(equicord.composer);

export function getVoiceRecorderPhase(channelId: string): Equicord.ComposerState["voiceRecorderPhase"] {
    return equicord.composer.getState(channelId)?.voiceRecorderPhase ?? null;
}

/** Stops an active recording or starts one when the recorder is closed. False when neither applies. */
export function toggleVoiceRecording(channelId: string): boolean {
    const state = equicord.composer.getState(channelId);
    if (state?.voiceRecorderPhase === "recording") return stopVoiceRecording(channelId);
    if (state?.voiceRecorderOpen !== false) return false;
    return startVoiceRecording(channelId);
}

/**
 * Phoenix's recorder hands its own recording to its own preview and never to plugins. A plugin that holds Ogg Opus
 * bytes (its own capture or a file) stages them here as a voice message with duration and waveform metadata.
 */
export { addVoiceMessage as stageVoiceMessage } from "./Composer";
