import { useEffect, useRef, useState } from "react";
import { getName, getVersion } from "@tauri-apps/api/app";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { ClearIcon } from "@/components/ui/icons";
import { Modal } from "@/components/ui/Modal";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { useT } from "@/i18n";
import { copyText } from "@/lib/clipboard";
import { cmd, CMD } from "@/lib/tauri";
import { useDeveloperStore } from "@/store/useDeveloperStore";
import { useAvailableUpdates, useUpdaterStore } from "@/store/useUpdaterStore";
import appIcon from "../../../src-tauri/icons/source/icon.svg";

const AUTHOR_NAME = "痕继痕迹";
const AUTHOR_HOME = "https://space.bilibili.com/39337803";
const REPO_NAME = "henjicc/say-it";
const REPO_HOME = "https://github.com/henjicc/say-it";
const LICENSE_URL = `${REPO_HOME}/blob/main/LICENSE`;
const LINK_BUTTON_CLASS =
  "-mr-2 rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] hover:bg-[var(--color-surface-hover)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]";
/** 连点图标这么多次打开开发者模式；从第 3 次起提示还差几次。 */
const DEVELOPER_TAPS = 7;
const DEVELOPER_HINT_FROM = 3;
/** 两次点击间隔超过这个时间就重新计数。 */
const TAP_RESET_MS = 1500;

export function AboutDialog({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const t = useT();
  const [appName, setAppName] = useState(() => t("common.brand"));
  const [appVersion, setAppVersion] = useState("");
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const developer = useDeveloperStore((s) => s.enabled);
  const setDeveloper = useDeveloperStore((s) => s.setEnabled);
  const updaterSnapshot = useUpdaterStore((s) => s.snapshot);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const openUpdateModal = useUpdaterStore((s) => s.openModal);
  const { appUpdate, modelUpdates, pluginUpdates } = useAvailableUpdates();
  const extraUpdateCount = modelUpdates.length + pluginUpdates.length;
  const activeAppUpdate = (updaterSnapshot?.phase === "downloading" || updaterSnapshot?.phase === "verifying" || updaterSnapshot?.phase === "ready")
    ? (updaterSnapshot.available ?? null)
    : appUpdate;
  const taps = useRef({ count: 0, at: 0 });
  const iconRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    taps.current = { count: 0, at: 0 };
    setMessage("");
    setError("");
    getName().then(setAppName).catch(() => {});
    getVersion().then(setAppVersion).catch(() => setAppVersion(t("settings.about.unknownVersion")));
  }, [open, t]);

  const tapIcon = () => {
    if (developer) return;
    const now = Date.now();
    const count = now - taps.current.at > TAP_RESET_MS ? 1 : taps.current.count + 1;
    taps.current = { count, at: now };
    if (count < DEVELOPER_HINT_FROM) return;
    if (count < DEVELOPER_TAPS) {
      const remaining = DEVELOPER_TAPS - count;
      setMessage(t(remaining === 1 ? "settings.about.devTapRemainingOne" : "settings.about.devTapRemainingOther", { count: remaining }));
      return;
    }
    taps.current = { count: 0, at: 0 };
    setError("");
    setDeveloper(true)
      .then(() => setMessage(t("settings.about.devEnabled")))
      .catch((reason) => {
        setMessage("");
        setError(t("settings.about.devEnableFailed", { error: String(reason) }));
      });
  };

  const turnOffDeveloper = () => {
    setError("");
    setDeveloper(false)
      .then(() => {
        setMessage(t("settings.about.devDisabled"));
        // 开关所在的行随之消失，焦点交给图标，键盘用户不会落到页面最外层。
        iconRef.current?.focus();
      })
      .catch((reason) => setError(t("settings.about.devDisableFailed", { error: String(reason) })));
  };

  const openExternal = (url: string, label: string) => {
    setError("");
    cmd(CMD.openExternalLink, { url }).catch((reason) => {
      setError(t("settings.about.openLinkFailed", { label, error: String(reason) }));
    });
  };

  const copyDiagnostics = async () => {
    setError("");
    setMessage("");
    try {
      const summary = await cmd<string>(CMD.getDiagnosticSummary);
      await copyText(summary);
      setMessage(t("settings.about.diagnosticsCopied"));
    } catch (reason) {
      setError(String(reason));
    }
  };

  const exportDiagnostics = async () => {
    setError("");
    setMessage("");
    try {
      const destination = await saveDialog({
        defaultPath: "say-it-diagnostics.zip",
        filters: [{ name: t("settings.diag.zipFilterName"), extensions: ["zip"] }],
      });
      if (!destination) return;
      await cmd(CMD.exportDiagnosticBundle, { destination, includeContent: false });
      setMessage(t("settings.about.diagnosticsExported"));
    } catch (reason) {
      setError(String(reason));
    }
  };

  const normalizedAppName = appName.replace(/！/g, "!");
  const displayName = normalizedAppName === "说吧!" || normalizedAppName === "說吧!" || normalizedAppName === "SayIt"
    ? t("common.brand")
    : normalizedAppName;
  const prerelease = appVersion.includes("-");

  return (
    <Modal
      open={open}
      onClose={onClose}
      scope="container"
      ariaLabel={t("settings.about.ariaLabel")}
      padded={false}
      className="max-w-[380px]"
    >
      <div className="relative flex flex-col items-center px-6 pt-7 pb-6">
        <IconButton size="sm" label={t("settings.about.close")} onClick={onClose} className="absolute top-3 right-3">
          <ClearIcon />
        </IconButton>
        {/* 图标是可点的：连点打开开发者模式。源图（1024）四周各留 100 的透明边，按 1024/824 放大，
            让圆角块正好铺满按钮；只用变换放大，不裁切，保留图标自身的圆角形状。 */}
        <button
          ref={iconRef}
          type="button"
          onClick={tapIcon}
          aria-label={t("settings.about.iconAria", { name: displayName })}
          className="block h-20 w-20 rounded-[18px] p-0 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] focus-visible:ring-offset-4 focus-visible:ring-offset-[var(--color-overlay)]"
        >
          <img src={appIcon} alt="" draggable={false} className="pointer-events-none block h-20 w-20 max-w-none scale-[1.243] select-none" />
        </button>

        <h2 className="mt-4 text-xl font-semibold text-[var(--color-fg)]">{displayName}</h2>
        <p className="mt-1 flex items-center gap-2 text-[13px] text-[var(--color-fg-muted)]">
          <span className="tabular-nums">{appVersion ? t("settings.about.version", { version: appVersion }) : "\u00A0"}</span>
          {prerelease && (
            <Pill className="px-2 py-px text-[11px]">{t("settings.about.prerelease")}</Pill>
          )}
        </p>
        {error ? (
          <p role="alert" className="mt-2 min-h-[18px] text-center text-xs text-[var(--color-err)]">{error}</p>
        ) : (
          <p role="status" aria-live="polite" className="mt-2 min-h-[18px] text-xs text-[var(--color-fg-subtle)]">
            {message}
          </p>
        )}

        <Group className="mt-3 w-full">
          <Row label={t("settings.about.author")}>
            <button
              type="button"
              onClick={() => openExternal(AUTHOR_HOME, t("settings.about.homepageLabel"))}
              className={LINK_BUTTON_CLASS}
            >
              {AUTHOR_NAME}
            </button>
          </Row>
          <Row label="GitHub">
            <button
              type="button"
              onClick={() => openExternal(REPO_HOME, t("settings.about.githubLabel"))}
              className={LINK_BUTTON_CLASS}
            >
              {REPO_NAME}
            </button>
          </Row>
          <Row label={t("settings.about.license")}>
            <button
              type="button"
              onClick={() => openExternal(LICENSE_URL, t("settings.about.license"))}
              className={LINK_BUTTON_CLASS}
            >
              GPL-3.0
            </button>
          </Row>
          <Row label={t("settings.about.softwareUpdate")}>
            {activeAppUpdate || extraUpdateCount > 0 ? (
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  onClose();
                  openUpdateModal();
                }}
              >
                {updaterSnapshot?.phase === "ready"
                  ? t("settings.about.installNow")
                  : activeAppUpdate && extraUpdateCount > 0
                    ? t("settings.about.viewUpdates")
                    : activeAppUpdate
                      ? t("settings.about.newVersion", { version: activeAppUpdate.version })
                      : modelUpdates.length > 0 && pluginUpdates.length > 0
                        ? t("settings.about.itemsUpdatable", { count: extraUpdateCount })
                        : pluginUpdates.length > 0
                          ? t(pluginUpdates.length === 1 ? "settings.about.pluginsUpdatableOne" : "settings.about.pluginsUpdatableOther", { count: pluginUpdates.length })
                          : t(modelUpdates.length === 1 ? "settings.about.modelsUpdatableOne" : "settings.about.modelsUpdatableOther", { count: modelUpdates.length })}
              </Button>
            ) : (
              <Button
                size="sm"
                disabled={updaterSnapshot?.phase === "checking"}
                onClick={() => {
                  setError("");
                  setMessage("");
                  void checkForUpdates(true).then((snap) => {
                    const store = useUpdaterStore.getState();
                    if (!snap) {
                      const err = store.actionError || store.snapshot?.error;
                      if (err) setError(err);
                      return;
                    }
                    if (store.modalOpen) {
                      onClose();
                    } else if (store.catalogCheckError) {
                      setError(store.catalogCheckError);
                    } else if (snap.phase === "upToDate" || snap.phase === "available") {
                      setMessage(t("settings.about.allUpToDate"));
                    } else if (snap.error) {
                      setError(snap.error);
                    }
                  });
                }}
              >
                {updaterSnapshot?.phase === "checking" ? t("settings.about.checking") : t("settings.about.checkUpdate")}
              </Button>
            )}
          </Row>
          <Row label={t("settings.about.diagnostics")} hint={t("settings.about.diagnosticsHint")}>
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant="text" onClick={() => void copyDiagnostics()}>
                {t("settings.about.copyDiagnostics")}
              </Button>
              <Button size="sm" onClick={() => void exportDiagnostics()}>
                {t("settings.about.exportDiagnostics")}
              </Button>
            </div>
          </Row>
          {developer && !import.meta.env.DEV && (
            <Row label={t("settings.about.developerMode")} controlId="about-developer-mode">
              <Switch id="about-developer-mode" checked onChange={turnOffDeveloper} label={t("settings.about.developerMode")} />
            </Row>
          )}
        </Group>
      </div>
    </Modal>
  );
}
