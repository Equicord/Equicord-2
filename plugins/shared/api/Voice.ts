export const getVoiceConnection = equicord.voice.connection.bind(equicord.voice);
export const getAudioDevices = equicord.voice.audioDevices?.bind(equicord.voice);
export const selectAudioDevice = equicord.voice.selectAudioDevice?.bind(equicord.voice);
export const getAudioDeviceState = equicord.voice.audioDeviceState?.bind(equicord.voice);
export const getVideoDevices = equicord.voice.videoDevices?.bind(equicord.voice);
export const selectVideoDevice = equicord.voice.selectVideoDevice?.bind(equicord.voice);
export const joinVoiceChannel = equicord.voice.join.bind(equicord.voice);
export const leaveVoiceChannel = equicord.voice.leave.bind(equicord.voice);
export const addVoiceConnectionListener = equicord.voice.onChange.bind(equicord.voice);
export const getStreams = equicord.voice.streams.bind(equicord.voice);
export const getStream = equicord.voice.stream.bind(equicord.voice);
export const getStreamOf = equicord.voice.streamOf.bind(equicord.voice);
export const parseStreamKey = equicord.voice.parseStreamKey.bind(equicord.voice);
export const makeStreamKey = equicord.voice.streamKey.bind(equicord.voice);
export const addStreamChangeListener = equicord.voice.onStreamChange.bind(equicord.voice);

/** False when this build cannot change stream quality or the account is not sharing in that channel. */
export function setStreamQuality(channelId: string, quality: { frameRate?: number | null; resolution?: number | null; }): boolean {
    return equicord.native.setStreamQuality?.(channelId, quality) ?? false;
}
export const canSetStreamQuality = (): boolean => equicord.native.canSetStreamQuality?.() ?? false;
