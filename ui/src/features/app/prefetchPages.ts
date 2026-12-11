import { fetchQuery, type Query } from "@/hooks/useCachedQuery";
import { audioDevicesQuery } from "@/features/audio/devices";
import { shortcutBindingsQuery } from "@/features/hotkeys/catalog";
import { useLocalModels } from "@/features/models/localModels";
import { useUpdaterStore } from "@/store/useUpdaterStore";
import { hardwareQuery } from "@/features/models/localModelNeeds";
import { useDeveloperStore } from "@/store/useDeveloperStore";
import { prefetchSubtitlePreviewAssets } from "@/features/subtitles/previewAssets";
import {
  dataRootQuery,
  diagnosticStatusQuery,
  historyFirstPageQuery,
  historyLearningQuery,
  setupStatusQuery,
  startupSettingsQuery,
  usageSummaryQuery,
} from "./pageQueries";

const PAGE_QUERIES: Query<unknown>[] = [
  setupStatusQuery,
  startupSettingsQuery,
  dataRootQuery,
  diagnosticStatusQuery,
  shortcutBindingsQuery,
  historyFirstPageQuery,
  historyLearningQuery,
  usageSummaryQuery,
  hardwareQuery,
  audioDevicesQuery,
];

async function loadDeveloperQueries(): Promise<Query<unknown>[]> {
  const [devPage, benchPanel] = await Promise.all([
    import("@/views/developer/DeveloperPage"),
    import("@/views/developer/ModelBenchPanel"),
  ]);
  return [
    devPage.traceStatsQuery,
    devPage.traceStatusQuery,
    devPage.traceRunsQuery,
    devPage.audioRecordingQuery,
    devPage.trainingSamplesQuery,
    benchPanel.benchModelsQuery,
  ];
}

/**
 * 窗口启动后把各页打开时要读的数据先读一遍，第一次切过去就是完整的；之后每次打开仍会在后台
 * 刷新。这里读失败不提示：页面打开时会再读一次，失败由页面显示。
 * 不少命令是同步的、跑在后端主线程上，所以一个读完再读下一个，不一下子全压上去。
 */
export async function prefetchPageData() {
  void prefetchSubtitlePreviewAssets();
  for (const query of PAGE_QUERIES) await fetchQuery(query).catch(() => undefined);
  if (useDeveloperStore.getState().enabled) {
    const developerQueries = await loadDeveloperQueries().catch(() => []);
    for (const query of developerQueries) await fetchQuery(query).catch(() => undefined);
  }
  const updater = useUpdaterStore.getState().snapshot ?? await useUpdaterStore.getState().refresh();
  if (updater?.autoCheck === false) {
    await useLocalModels.getState().hydrateCached().catch(() => undefined);
  } else {
    await useLocalModels.getState().load().catch(() => undefined);
  }
}
