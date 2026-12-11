import type { Query } from "@/hooks/useCachedQuery";
import {
  CMD,
  cmd,
  type DataRootStatus,
  type DiagnosticStatus,
  type HistoryPage,
  type LearningOverview,
  type LearningRule,
  type SetupStatus,
  type UsageSummary,
} from "@/lib/tauri";

/**
 * 主业务页面查询描述符的唯一定义源（无 React/UI 依赖），
 * 供启动预取（`prefetchPages.ts`）与各视图共享，避免静态导入击穿路由懒加载。
 */
export interface StartupStatus {
  autostart?: boolean;
  silentStart?: boolean;
}

export interface HistoryQueryParams {
  search: string;
  status: string;
  taskKind: string;
  offset: number;
}

export interface HistoryResult {
  params: string;
  page: HistoryPage;
}

export const HISTORY_PAGE_SIZE = 30;
export const HISTORY_FIRST_PAGE_PARAMS: HistoryQueryParams = {
  search: "",
  status: "",
  taskKind: "",
  offset: 0,
};

/** 只缓存首页（启动时预取）和最近一次筛选或翻页的结果，不按每个搜索词各存一份。 */
export function historyPageQuery(params: HistoryQueryParams): Query<HistoryResult> {
  const key = JSON.stringify(params);
  const isFirst = key === JSON.stringify(HISTORY_FIRST_PAGE_PARAMS);
  return {
    key: isFirst ? "historyPage:first" : "historyPage:filtered",
    paramsKey: isFirst ? undefined : key,
    load: async () => ({
      params: key,
      page: await cmd<HistoryPage>(CMD.queryHistory, {
        query: { ...params, limit: HISTORY_PAGE_SIZE },
      }),
    }),
  };
}

export const historyFirstPageQuery = historyPageQuery(HISTORY_FIRST_PAGE_PARAMS);

export const historyLearningQuery: Query<{ overview: LearningOverview; rules: LearningRule[] }> = {
  key: "historyLearning",
  load: async () => {
    const [overview, rules] = await Promise.all([
      cmd<LearningOverview>(CMD.getLearningOverview),
      cmd<LearningRule[]>(CMD.queryLearningRules, { query: { search: "", status: "" } }),
    ]);
    return { overview, rules };
  },
};

export const setupStatusQuery: Query<SetupStatus> = {
  key: "setupStatus",
  load: () => cmd<SetupStatus>(CMD.getSetupStatus),
};

export const startupSettingsQuery: Query<StartupStatus> = {
  key: "startupSettings",
  load: () => cmd<StartupStatus>(CMD.getStartupSettings),
};

export const dataRootQuery: Query<DataRootStatus> = {
  key: "dataRootStatus",
  load: () => cmd<DataRootStatus>(CMD.getDataRootStatus),
};

export const diagnosticStatusQuery: Query<DiagnosticStatus> = {
  key: "diagnosticStatus",
  load: () => cmd<DiagnosticStatus>(CMD.getDiagnosticStatus),
};

export const usageSummaryQuery: Query<UsageSummary> = {
  key: "usageSummary",
  load: () => cmd<UsageSummary>(CMD.getUsageSummary),
};
