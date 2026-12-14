import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/cn";
import { FileCard, useFileDrop, useFilePick } from "@/features/transcription/filePicker";
import { useT, type MessageKey } from "@/i18n";
import { useCompareStore, type CompareSourceMode } from "@/store/useCompareStore";

const SOURCE_OPTIONS: { value: CompareSourceMode; labelKey: MessageKey }[] = [
  { value: "record", labelKey: "models.compare.sourceRecord" },
  { value: "upload", labelKey: "models.compare.sourceUpload" },
];

export function SourcePicker() {
  const t = useT();
  const sourceMode = useCompareStore((s) => s.prefs.sourceMode);
  const patch = useCompareStore((s) => s.patch);
  const phase = useCompareStore((s) => s.phase);
  const selectedFile = useCompareStore((s) => s.selectedFile);
  const setSelectedFile = useCompareStore((s) => s.setSelectedFile);
  const disabled = phase !== "idle";

  const { pickState, message, loadFileInfo, pickFile } = useFilePick(setSelectedFile);
  const dragActive = useFileDrop(loadFileInfo, sourceMode === "upload" && !disabled);

  return (
    <div className="flex flex-col gap-3">
      <div className="inline-flex w-fit gap-1 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-1">
        {SOURCE_OPTIONS.map((option) => (
          <Button
            key={option.value}
            type="button"
            size="sm"
            variant={sourceMode === option.value ? "primary" : "ghost"}
            disabled={disabled}
            className={cn(sourceMode !== option.value && "border-transparent bg-transparent")}
            onClick={() => patch({ sourceMode: option.value })}
          >
            {t(option.labelKey)}
          </Button>
        ))}
      </div>

      {sourceMode === "upload" && (
        <FileCard
          file={selectedFile}
          dragActive={dragActive}
          disabled={disabled}
          pickState={pickState}
          message={message}
          onPick={pickFile}
          statusTone="idle"
          statusText={selectedFile ? t("models.compare.fileSelected") : ""}
        />
      )}
    </div>
  );
}
