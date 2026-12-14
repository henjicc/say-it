import { zhCommon } from "./zh/common";
import { zhHantCommon } from "./zh-Hant/common";
import { enCommon } from "./en/common";
import { zhSettings } from "./zh/settings";
import { zhHantSettings } from "./zh-Hant/settings";
import { enSettings } from "./en/settings";
import { zhDictation } from "./zh/dictation";
import { zhHantDictation } from "./zh-Hant/dictation";
import { enDictation } from "./en/dictation";
import { zhSubtitles } from "./zh/subtitles";
import { zhHantSubtitles } from "./zh-Hant/subtitles";
import { enSubtitles } from "./en/subtitles";
import { zhTranscription } from "./zh/transcription";
import { zhHantTranscription } from "./zh-Hant/transcription";
import { enTranscription } from "./en/transcription";
import { zhAssistant } from "./zh/assistant";
import { zhHantAssistant } from "./zh-Hant/assistant";
import { enAssistant } from "./en/assistant";
import { zhModels } from "./zh/models";
import { zhHantModels } from "./zh-Hant/models";
import { enModels } from "./en/models";
import { zhOnboarding } from "./zh/onboarding";
import { zhHantOnboarding } from "./zh-Hant/onboarding";
import { enOnboarding } from "./en/onboarding";
import { zhDeveloper } from "./zh/developer";
import { zhHantDeveloper } from "./zh-Hant/developer";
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

export const zhHantMessages: Record<MessageKey, string> = {
  ...zhHantCommon,
  ...zhHantSettings,
  ...zhHantDictation,
  ...zhHantSubtitles,
  ...zhHantTranscription,
  ...zhHantAssistant,
  ...zhHantModels,
  ...zhHantOnboarding,
  ...zhHantDeveloper,
};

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
  "zh-Hans": zhMessages,
  "zh-Hant": zhHantMessages,
  en: enMessages,
};
