export type ComposerAttachment = Equicord.ComposerAttachment;
export type ComposerVoiceMetadata = Equicord.ComposerVoiceMetadata;

export const getAttachments = equicord.composer.getAttachments.bind(equicord.composer);
export const removeAttachment = equicord.composer.removeAttachment.bind(equicord.composer);
export const clearAttachments = equicord.composer.clearAttachments.bind(equicord.composer);
/** Files this plugin staged. Other plugins' and the user's files are never listed or removed by these. */
export const getOwnedAttachments = equicord.composer.getOwnedAttachments.bind(equicord.composer);
export const clearOwnedAttachments = equicord.composer.clearOwnedAttachments.bind(equicord.composer);
export const replaceAttachment = equicord.composer.replaceAttachment.bind(equicord.composer);
/** Stage Ogg Opus bytes as a voice message. Duration and waveform are analysed when not given. Does not send. */
export const addVoiceMessage = equicord.composer.addVoiceMessage.bind(equicord.composer);

/**
 * Stage an image the way `attachImage` does, but remember which tray entry it became. Staging again from the same
 * owner first removes that earlier entry, so regenerating does not pile up copies while the user's own files stay.
 */
export function createStagedOutput(attach: (channelId: string, bytes: Uint8Array) => Promise<boolean>) {
    const own = new Map<string, Set<string>>();
    const ids = (channelId: string) => new Set((getAttachments(channelId) ?? []).map(file => file.id));

    return {
        async stage(channelId: string, bytes: Uint8Array): Promise<boolean> {
            const earlier = own.get(channelId);
            if (earlier?.size) clearAttachments(channelId, file => earlier.has(file.id));
            const before = ids(channelId);
            if (!await attach(channelId, bytes)) return false;
            const added = [...ids(channelId)].filter(id => !before.has(id));
            if (added.length) own.set(channelId, new Set(added)); else own.delete(channelId);
            return true;
        },
        /** Remove what this output staged and has not been removed since. Returns how many removals were queued. */
        discard(channelId?: string): number {
            let removed = 0;
            for (const [channel, staged] of own) {
                if (channelId !== undefined && channel !== channelId) continue;
                removed += clearAttachments(channel, file => staged.has(file.id));
                own.delete(channel);
            }
            return removed;
        },
    };
}
