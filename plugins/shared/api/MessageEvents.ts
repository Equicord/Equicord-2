import { ChannelStore, MessageStore, PermissionStore } from "@api/Stores";
import { PermissionsBits } from "@utils/constants";

export function addMessageLinkTooltip(rule: Equicord.MessageLinkTooltip) {
    const channel = ChannelStore.getChannel(rule.targetChannelId);
    if (!channel) throw new Error("Unknown message link destination");
    // The native header rechecks the exact reply reference and both cached
    // rows. No history request is needed, even before guild roles hydrate.
    if (rule.reply && rule.channelId === rule.targetChannelId && MessageStore.getMessage(rule.channelId, rule.targetMessageId))
        return equicord.ui.messageLinks.addTooltip(rule);
    if (channel.type !== 1 && channel.type !== 3) {
        const { VIEW_CHANNEL, READ_MESSAGE_HISTORY, MANAGE_THREADS } = PermissionsBits;
        const privateThread = channel.type === 12;
        const thread = privateThread || channel.type === 10 || channel.type === 11;
        if ((thread && !ChannelStore.getChannel(channel.parent_id))
            || !PermissionStore.can(VIEW_CHANNEL | READ_MESSAGE_HISTORY, channel)
            || (privateThread && !PermissionStore.can(MANAGE_THREADS, channel) && !ChannelStore.isThreadMember(channel.id))) {
            throw new Error("Cannot read the message link destination");
        }
    }
    return equicord.ui.messageLinks.addTooltip(rule);
}

export type CodeBlockToken = Equicord.CodeBlockToken;
export type CodeBlockHighlight = Equicord.CodeBlockHighlight;
export const addCodeBlockTokens = equicord.ui.codeBlocks.addTokens.bind(equicord.ui.codeBlocks);

export type InlineTextStyle = Equicord.InlineTextStyle;
export const addInlineTextStyle = equicord.ui.inlineText.addStyle.bind(equicord.ui.inlineText);
export type InlineEmoji = Equicord.InlineEmoji;
export const addInlineEmoji = equicord.ui.inlineText.addEmoji.bind(equicord.ui.inlineText);

export type MessageObject = Equicord.OutgoingMessage;
export type MessageEditObject = Equicord.EditedMessage;
export type SendMessageOptions = Equicord.SendMessageOptions;
export type SendMessageProps = Equicord.SendMessageProps;
export type MessageClickEvent = Equicord.MessageClickEvent;
export type MessageSelectionEvent = Equicord.MessageSelectionEvent;
export const onMessageSelection = equicord.messages.onSelection.bind(equicord.messages);
export const addRevealShortcut = equicord.ui.spoilers.addRevealShortcut.bind(equicord.ui.spoilers);
export type ReplyPreviewHoverEvent = Equicord.ReplyPreviewHoverEvent;
export const onReplyPreviewHover = equicord.messages.onReplyPreviewHover.bind(equicord.messages);
export type ForwardPreviewHoverEvent = Equicord.ForwardPreviewHoverEvent;
export const onForwardPreviewHover = equicord.messages.onForwardPreviewHover.bind(equicord.messages);
export type InlineLinkHoverEvent = Equicord.InlineLinkHoverEvent;
export const onInlineLinkHover = equicord.messages.onInlineLinkHover.bind(equicord.messages);
export type SpoilerRevealEvent = Equicord.SpoilerRevealEvent;
export const onSpoilerReveal = equicord.messages.onSpoilerReveal.bind(equicord.messages);

export type MessageSendListener = (channelId: string, messageObj: MessageObject, options: SendMessageOptions, props: SendMessageProps) => void | { cancel: boolean; };
export type MessageEditListener = (channelId: string, messageId: string, messageObj: MessageEditObject) => void | { cancel: boolean; };
export type MessageClickListener = (message: Record<string, any>, channel: Record<string, any>, event: MessageClickEvent) => void;

const sendListeners = new Map<MessageSendListener, () => void>();
const editListeners = new Map<MessageEditListener, () => void>();
const clickListeners = new Map<MessageClickListener, () => void>();

export function addMessagePreSendListener(listener: MessageSendListener) {
    sendListeners.get(listener)?.();
    sendListeners.set(listener, equicord.messages.onBeforeSend(listener));
    return listener;
}

export function addMessagePreEditListener(listener: MessageEditListener) {
    editListeners.get(listener)?.();
    editListeners.set(listener, equicord.messages.onBeforeEdit(listener));
    return listener;
}

export function removeMessagePreSendListener(listener: MessageSendListener) {
    sendListeners.get(listener)?.();
    return sendListeners.delete(listener);
}

export function removeMessagePreEditListener(listener: MessageEditListener) {
    editListeners.get(listener)?.();
    return editListeners.delete(listener);
}

export function addMessageClickListener(listener: MessageClickListener) {
    clickListeners.get(listener)?.();
    clickListeners.set(listener, equicord.messages.onClick(listener));
    return listener;
}

export function removeMessageClickListener(listener: MessageClickListener) {
    clickListeners.get(listener)?.();
    return clickListeners.delete(listener);
}
