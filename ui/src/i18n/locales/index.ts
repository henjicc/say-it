import { zhCommon } from "./zh/common";
import { enCommon } from "./en/common";
import { zhSettings } from "./zh/settings";
import { enSettings } from "./en/settings";
import { zhDictation } from "./zh/dictation";
import { enDictation } from "./en/dictation";
import { zhSubtitles } from "./zh/subtitles";
import { enSubtitles } from "./en/subtitles";
import { zhTranscription } from "./zh/transcription";
import { enTranscription } from "./en/transcription";
import { zhAssistant } from "./zh/assistant";
import { enAssistant } from "./en/assistant";
import { zhModels } from "./zh/models";
import { enModels } from "./en/models";
import { zhOnboarding } from "./zh/onboarding";
import { enOnboarding } from "./en/onboarding";
import { zhDeveloper } from "./zh/developer";
import { enDeveloper } from "./en/developer";
import type { Locale } from "../locale";

export const zhMessages = {
  ...zhCommon,
  ...zhSettings,
  ...zhDictation,
  ...zhSubtitles,
  ...zhTranscription,
  ...zhAssistant,
  ...zhModels,
  ...zhOnboarding,
  ...zhDeveloper,
} as const;

export type MessageKey = keyof typeof zhMessages;

export const enMessages: Record<MessageKey, string> = {
  ...enCommon,
  ...enSettings,
  ...enDictation,
  ...enSubtitles,
  ...enTranscription,
  ...enAssistant,
  ...enModels,
  ...enOnboarding,
  ...enDeveloper,
};

export const MESSAGES: Record<Locale, Record<MessageKey, string>> = {
  zh: zhMessages,
  en: enMessages,
};
