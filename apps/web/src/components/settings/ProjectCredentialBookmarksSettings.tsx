import { useAtomValue } from "@effect/atom-react";
import {
  configuredSecretSources,
  parseCredentialEnvVar,
  secretRequestFailureMessage,
  secretRequestReference,
} from "@t3tools/client-runtime/secret-request";
import {
  isAtomCommandInterrupted,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import {
  AuthProvidersManageScope,
  type EnvironmentId,
  type ProjectCredentialSummary,
  type ProjectId,
  type SecretProviderId,
} from "@t3tools/contracts";
import { T, useGT, useMessages, Var } from "gt-react";
import { FileTextIcon, UploadIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { cn, randomUUID } from "../../lib/utils";
import { useEnvironmentSettings, useUpdateEnvironmentSettings } from "../../hooks/useSettings";
import { serverEnvironment } from "../../state/server";
import { useEnvironmentScope } from "../../state/session";
import { useAtomCommand } from "../../state/use-atom-command";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Checkbox } from "../ui/checkbox";
import { Input } from "../ui/input";
import { Select, SelectItem, SelectPopup, SelectTrigger, SelectValue } from "../ui/select";
import { Switch } from "../ui/switch";
import { Textarea } from "../ui/textarea";
import {
  buildBulkCredentialSaveFields,
  MAX_DOTENV_BYTES,
  parseDotenvContent,
  readRememberedVault,
  suggestDotenvItemTitle,
  writeRememberedVault,
} from "./projectCredentialsImport.logic";
import { SettingsRow, SettingsSection } from "./settingsLayout";

type CredentialEntryMode = "link" | "create" | "import";

export function ProjectCredentialBookmarksSettings({
  environmentId,
  projectId,
}: {
  readonly environmentId: EnvironmentId;
  readonly projectId: ProjectId;
}) {
  const gt = useGT();
  const messages = useMessages();
  const config = useAtomValue(serverEnvironment.configValueAtom(environmentId));
  const canManage = useEnvironmentScope(environmentId, AuthProvidersManageScope);
  const providers = useEnvironmentSettings(environmentId, (settings) => settings.secretProviders);
  const bookmarks = useEnvironmentSettings(
    environmentId,
    (settings) => settings.projectCredentialBookmarks[projectId] ?? {},
  );
  const update = useUpdateEnvironmentSettings(environmentId);
  const listCredentials = useAtomCommand(serverEnvironment.listProjectCredentials, {
    label: "list project credentials",
    reportFailure: false,
    reportDefect: false,
  });
  const saveCredential = useAtomCommand(serverEnvironment.saveProjectCredential, {
    label: "save project credential",
    reportFailure: false,
    reportDefect: false,
  });
  const sources = configuredSecretSources(providers, messages);
  const [mode, setMode] = useState<CredentialEntryMode>("link");
  const [label, setLabel] = useState("");
  const [sourceId, setSourceId] = useState<SecretProviderId | null>(null);
  const [reference, setReference] = useState("");
  const [vaultDraft, setVaultDraft] = useState<string | null>(null);
  const [secretValue, setSecretValue] = useState("");
  const [envVar, setEnvVar] = useState("");
  const [autoGrant, setAutoGrant] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [syncedCredentials, setSyncedCredentials] = useState<
    ReadonlyArray<ProjectCredentialSummary>
  >([]);

  // Bulk `.env` import state
  const [importItemTitle, setImportItemTitle] = useState("");
  const [importItemTitleTouched, setImportItemTitleTouched] = useState(false);
  const [importFileName, setImportFileName] = useState<string | null>(null);
  const [importRawText, setImportRawText] = useState("");
  const [deselectedKeys, setDeselectedKeys] = useState<ReadonlySet<string>>(() => new Set());
  const [draggingFile, setDraggingFile] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const syncSupported = config?.projectCredentialsSync === true;

  const refreshSynced = () => {
    if (!syncSupported) return;
    void listCredentials({ environmentId, input: { projectId } }).then((result) => {
      if (result._tag === "Success") {
        setSyncedCredentials(result.value.credentials.filter((entry) => entry.source === "synced"));
      }
    });
  };

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- loads host-synced Boat credentials from the server RPC when the viewed project or sync capability changes
  useEffect(() => {
    if (!syncSupported) return;
    let cancelled = false;
    void listCredentials({ environmentId, input: { projectId } }).then((result) => {
      if (!cancelled && result._tag === "Success") {
        setSyncedCredentials(result.value.credentials.filter((entry) => entry.source === "synced"));
      }
    });
    return () => {
      cancelled = true;
    };
  }, [environmentId, listCredentials, projectId, syncSupported]);

  const effectiveSourceId = sourceId ?? (sources.length === 1 ? (sources[0]?.id ?? null) : null);
  const source = sources.find((entry) => entry.id === effectiveSourceId);
  const rememberedVault =
    effectiveSourceId !== null ? readRememberedVault(environmentId, effectiveSourceId) : "";
  const vault = vaultDraft ?? rememberedVault;
  const vaultValid = Boolean(vault.trim()) && vault.trim().length <= 120 && !/[\r\n]/.test(vault);
  const parsedReference = source ? secretRequestReference(source, reference) : undefined;
  const trimmedEnvVar = envVar.trim();
  const parsedEnvVar = trimmedEnvVar.length > 0 ? parseCredentialEnvVar(trimmedEnvVar) : undefined;
  const envVarValid = trimmedEnvVar.length === 0 || parsedEnvVar !== undefined;

  const existingEnvVars = new Set<string>();
  for (const bookmark of Object.values(bookmarks)) {
    if (bookmark.envVar !== undefined) {
      existingEnvVars.add(bookmark.envVar);
    }
  }

  const parsedImport =
    mode === "import" && (importFileName !== null || importRawText.trim().length > 0)
      ? parseDotenvContent(importRawText)
      : null;
  const selectableImportEntries =
    parsedImport === null ? [] : parsedImport.entries.filter((entry) => !entry.blocked);
  const selectedImportKeys = new Set(
    selectableImportEntries
      .filter((entry) => !deselectedKeys.has(entry.key))
      .map((entry) => entry.key),
  );
  const selectedImportCount = selectedImportKeys.size;
  const allSelectableChecked =
    selectableImportEntries.length > 0 && selectedImportCount === selectableImportEntries.length;

  if (config?.projectCredentialBookmarks !== true) return null;
  if (!canManage && syncedCredentials.length === 0) return null;

  const canSubmitLink =
    !saving && Boolean(label.trim()) && parsedReference !== undefined && envVarValid;
  const canSubmitCreate =
    !saving &&
    Boolean(label.trim()) &&
    source !== undefined &&
    vaultValid &&
    Boolean(secretValue.trim()) &&
    envVarValid;
  const canSubmitImport =
    !saving &&
    source !== undefined &&
    vaultValid &&
    Boolean(importItemTitle.trim()) &&
    importItemTitle.trim().length <= 100 &&
    selectedImportCount > 0;

  const clearImportSelection = () => {
    setImportFileName(null);
    setImportRawText("");
    setDeselectedKeys(new Set());
    if (!importItemTitleTouched) {
      setImportItemTitle("");
    }
    if (fileInputRef.current !== null) {
      fileInputRef.current.value = "";
    }
  };

  const loadDotenvFile = async (file: File) => {
    setError(null);
    setNotice(null);
    if (file.size > MAX_DOTENV_BYTES) {
      setError(gt("That file is larger than 1 MB. Choose a smaller .env file."));
      return;
    }
    let text: string;
    try {
      text = await file.text();
    } catch {
      setError(gt("Could not read that file. Try choosing it again or pasting its contents."));
      return;
    }
    setImportFileName(file.name);
    setImportRawText(text);
    setDeselectedKeys(new Set());
    if (!importItemTitleTouched) {
      setImportItemTitle(suggestDotenvItemTitle(file.name));
    }
  };

  const handleFileInputChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (file === undefined) return;
    void loadDotenvFile(file);
  };

  const handleImportDrop = (event: React.DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDraggingFile(false);
    if (saving) return;
    const file = event.dataTransfer.files?.[0];
    if (file !== undefined) {
      void loadDotenvFile(file);
    }
  };

  const handleLinkSubmit = (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!parsedReference || !label.trim() || !envVarValid || saving) return;
    setSaving(true);
    setError(null);
    setNotice(null);
    update(
      {
        projectCredentialBookmarks: {
          [projectId]: {
            [randomUUID()]: {
              label: label.trim(),
              reference: parsedReference,
              ...(parsedEnvVar !== undefined ? { envVar: parsedEnvVar } : {}),
              autoGrant,
            },
          },
        },
      },
      {
        onSaved: () => {
          setLabel("");
          setReference("");
          setEnvVar("");
          setAutoGrant(true);
          setSaving(false);
        },
        onFailed: () => setSaving(false),
      },
    );
  };

  const handleCreateSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canSubmitCreate || source === undefined) return;
    const trimmedSecret = secretValue.trim();
    const trimmedVault = vault.trim();
    setSaving(true);
    setError(null);
    setNotice(null);
    setSecretValue("");
    const result = await saveCredential({
      environmentId,
      input: {
        projectId,
        provider: source.id,
        vault: trimmedVault,
        label: label.trim(),
        fields: [
          {
            name: parsedEnvVar ?? label.trim(),
            label: label.trim(),
            value: trimmedSecret,
            ...(parsedEnvVar !== undefined ? { envVar: parsedEnvVar } : {}),
          },
        ],
        autoGrant,
      },
    });
    setSaving(false);
    if (result._tag === "Success") {
      writeRememberedVault(environmentId, source.id, trimmedVault);
      setLabel("");
      setEnvVar("");
      setAutoGrant(true);
      refreshSynced();
      return;
    }
    setSecretValue(trimmedSecret);
    if (!isAtomCommandInterrupted(result)) {
      setError(secretRequestFailureMessage(squashAtomCommandFailure(result), messages));
    }
  };

  const handleImportSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canSubmitImport || source === undefined || parsedImport === null) return;
    const fields = buildBulkCredentialSaveFields(parsedImport.entries, selectedImportKeys);
    if (fields.length === 0) return;

    const trimmedVault = vault.trim();
    const trimmedItemTitle = importItemTitle.trim();
    const savedRawText = importRawText;
    const savedFileName = importFileName;
    const savedDeselected = deselectedKeys;

    setSaving(true);
    setError(null);
    setNotice(null);
    // Clear raw secrets from state immediately while the save request is in flight.
    setImportRawText("");
    setImportFileName(null);

    const result = await saveCredential({
      environmentId,
      input: {
        projectId,
        provider: source.id,
        vault: trimmedVault,
        label: trimmedItemTitle,
        fields,
        autoGrant,
      },
    });
    setSaving(false);
    if (result._tag === "Success") {
      writeRememberedVault(environmentId, source.id, trimmedVault);
      setImportItemTitle("");
      setImportItemTitleTouched(false);
      setDeselectedKeys(new Set());
      setAutoGrant(true);
      setNotice(
        fields.length === 1
          ? gt("Saved 1 secret to 1Password and authorized it for this project.")
          : gt("Saved {count} secrets to 1Password and authorized them for this project.", {
              count: fields.length,
            }),
      );
      refreshSynced();
      return;
    }
    setImportRawText(savedRawText);
    setImportFileName(savedFileName);
    setDeselectedKeys(savedDeselected);
    if (!isAtomCommandInterrupted(result)) {
      setError(secretRequestFailureMessage(squashAtomCommandFailure(result), messages));
    }
  };

  const importSummaryNotes: Array<string> = [];
  if (parsedImport !== null) {
    if (parsedImport.emptyKeys.length === 1) {
      importSummaryNotes.push(gt("Skipped 1 empty value"));
    } else if (parsedImport.emptyKeys.length > 1) {
      importSummaryNotes.push(
        gt("Skipped {count} empty values", { count: parsedImport.emptyKeys.length }),
      );
    }
    if (parsedImport.duplicateKeys.length === 1) {
      importSummaryNotes.push(gt("Merged 1 duplicate key"));
    } else if (parsedImport.duplicateKeys.length > 1) {
      importSummaryNotes.push(
        gt("Merged {count} duplicate keys", { count: parsedImport.duplicateKeys.length }),
      );
    }
    if (parsedImport.invalidLines.length === 1) {
      importSummaryNotes.push(
        gt("Ignored 1 invalid line (line {line})", { line: parsedImport.invalidLines[0]!.line }),
      );
    } else if (parsedImport.invalidLines.length > 1) {
      importSummaryNotes.push(
        gt("Ignored {count} invalid lines", { count: parsedImport.invalidLines.length }),
      );
    }
  }

  return (
    <SettingsSection title={gt("Project credentials")}>
      <p className="px-4 py-3 text-xs text-muted-foreground">
        <T>
          Authorize 1Password credentials for this project. Auto-use credentials are provided to
          agents, terminals, and new Boats created for this project without signing in to 1Password
          again.
        </T>
      </p>
      {Object.entries(bookmarks).map(([id, bookmark]) => {
        const isAutoGrant = bookmark.autoGrant !== false;
        return (
          <SettingsRow
            key={id}
            title={
              <span className="flex flex-wrap items-center gap-1.5">
                <span>{bookmark.label}</span>
                {bookmark.envVar !== undefined ? (
                  <Badge variant="outline">
                    <code>{bookmark.envVar}</code>
                  </Badge>
                ) : null}
              </span>
            }
            description={bookmark.reference.reference}
            control={
              canManage ? (
                <div className="flex items-center gap-3">
                  <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <span>
                      <T>Auto-use</T>
                    </span>
                    <Switch
                      checked={isAutoGrant}
                      disabled={saving}
                      aria-label={gt("Auto-use credential")}
                      onCheckedChange={(checked) =>
                        update({
                          projectCredentialBookmarks: {
                            [projectId]: {
                              [id]: {
                                ...bookmark,
                                autoGrant: checked,
                              },
                            },
                          },
                        })
                      }
                    />
                  </label>
                  <Button
                    size="xs"
                    variant="ghost"
                    disabled={saving}
                    onClick={() =>
                      update({ projectCredentialBookmarks: { [projectId]: { [id]: null } } })
                    }
                  >
                    <T>Remove</T>
                  </Button>
                </div>
              ) : null
            }
          />
        );
      })}
      {syncedCredentials.map((credential) => (
        <SettingsRow
          key={`synced:${credential.id}`}
          title={
            <span className="flex flex-wrap items-center gap-1.5">
              <span>{credential.label}</span>
              {credential.envVar !== undefined ? (
                <Badge variant="outline">
                  <code>{credential.envVar}</code>
                </Badge>
              ) : null}
              <Badge variant="secondary">
                <T>Synced from managing host</T>
              </Badge>
            </span>
          }
          description={
            credential.autoGrant
              ? gt("Authorized for automatic use on this Boat")
              : gt("Synced from managing host")
          }
          control={null}
        />
      ))}
      {canManage && sources.length > 0 ? (
        <div className="flex flex-col gap-2 px-4 py-3">
          {syncSupported ? (
            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                type="button"
                size="xs"
                variant={mode === "link" ? "secondary" : "ghost"}
                disabled={saving}
                onClick={() => {
                  setMode("link");
                  setError(null);
                  setNotice(null);
                }}
              >
                <T>Link existing reference</T>
              </Button>
              <Button
                type="button"
                size="xs"
                variant={mode === "create" ? "secondary" : "ghost"}
                disabled={saving}
                onClick={() => {
                  setMode("create");
                  setError(null);
                  setNotice(null);
                }}
              >
                <T>Save new to 1Password</T>
              </Button>
              <Button
                type="button"
                size="xs"
                variant={mode === "import" ? "secondary" : "ghost"}
                disabled={saving}
                onClick={() => {
                  setMode("import");
                  setError(null);
                  setNotice(null);
                }}
              >
                <T>Import .env</T>
              </Button>
            </div>
          ) : null}
          <form
            className="flex flex-col gap-2"
            autoComplete="off"
            onSubmit={
              mode === "import"
                ? (e) => void handleImportSubmit(e)
                : mode === "create"
                  ? (e) => void handleCreateSubmit(e)
                  : handleLinkSubmit
            }
          >
            {mode !== "import" ? (
              <Input
                aria-label={gt("Credential name")}
                placeholder={gt("Credential name")}
                value={label}
                maxLength={100}
                disabled={saving}
                onChange={(event) => setLabel(event.currentTarget.value)}
              />
            ) : null}
            <Select
              value={effectiveSourceId}
              onValueChange={(id) => {
                setSourceId(sources.find((entry) => entry.id === id)?.id ?? null);
                setVaultDraft(null);
              }}
            >
              <SelectTrigger size="sm" aria-label={gt("Secret provider")} disabled={saving}>
                <SelectValue>{source?.label ?? gt("Select a secret provider")}</SelectValue>
              </SelectTrigger>
              <SelectPopup>
                {sources.map((entry) => (
                  <SelectItem key={entry.id} value={entry.id}>
                    {entry.label}
                  </SelectItem>
                ))}
              </SelectPopup>
            </Select>
            {mode === "link" ? (
              <Input
                aria-label={gt("Secret reference")}
                placeholder={source?.referencePlaceholder ?? "op://vault/item/field"}
                value={reference}
                maxLength={1024}
                disabled={saving}
                onChange={(event) => setReference(event.currentTarget.value)}
              />
            ) : mode === "create" ? (
              <>
                <Input
                  aria-label={gt("Vault name or ID")}
                  placeholder={gt("Vault name or ID")}
                  value={vault}
                  maxLength={120}
                  disabled={saving}
                  onChange={(event) => setVaultDraft(event.currentTarget.value)}
                />
                <Input
                  type="password"
                  aria-label={gt("Secret value")}
                  placeholder={gt("Paste the secret")}
                  value={secretValue}
                  disabled={saving}
                  onChange={(event) => setSecretValue(event.currentTarget.value)}
                />
              </>
            ) : (
              <>
                <Input
                  aria-label={gt("Vault name or ID")}
                  placeholder={gt("Vault name or ID")}
                  value={vault}
                  maxLength={120}
                  disabled={saving}
                  onChange={(event) => setVaultDraft(event.currentTarget.value)}
                />
                <Input
                  aria-label={gt("1Password item name")}
                  placeholder={gt("1Password item name (e.g. .env)")}
                  value={importItemTitle}
                  maxLength={100}
                  disabled={saving}
                  onChange={(event) => {
                    setImportItemTitle(event.currentTarget.value);
                    setImportItemTitleTouched(true);
                  }}
                />
                <input
                  ref={fileInputRef}
                  type="file"
                  className="sr-only"
                  aria-label={gt("Choose .env file")}
                  disabled={saving}
                  onChange={handleFileInputChange}
                />
                <div
                  className={cn(
                    "flex flex-col gap-2 rounded-lg border border-dashed border-input bg-muted/20 p-3 transition-colors",
                    draggingFile && "border-primary bg-primary/5",
                  )}
                  onDragOver={(event) => {
                    event.preventDefault();
                    if (!saving) setDraggingFile(true);
                  }}
                  onDragLeave={(event) => {
                    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
                      setDraggingFile(false);
                    }
                  }}
                  onDrop={handleImportDrop}
                >
                  {importFileName !== null ? (
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="flex min-w-0 items-center gap-1.5 text-xs font-medium text-foreground">
                        <FileTextIcon
                          className="size-3.5 shrink-0 text-muted-foreground"
                          aria-hidden
                        />
                        <span className="truncate font-mono">{importFileName}</span>
                      </span>
                      <div className="flex items-center gap-1.5">
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={saving}
                          onClick={() => fileInputRef.current?.click()}
                        >
                          <T>Replace file</T>
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          disabled={saving}
                          onClick={clearImportSelection}
                        >
                          <T>Clear</T>
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <>
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
                          <UploadIcon className="size-3.5 shrink-0" aria-hidden />
                          <T>Drop a .env file here or paste variables below</T>
                        </span>
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={saving}
                          onClick={() => fileInputRef.current?.click()}
                        >
                          <T>Choose .env file</T>
                        </Button>
                      </div>
                      <Textarea
                        size="sm"
                        rows={4}
                        aria-label={gt(".env contents")}
                        placeholder={gt("Paste .env variables (KEY=value, one per line)")}
                        value={importRawText}
                        disabled={saving}
                        spellCheck={false}
                        autoComplete="off"
                        autoCorrect="off"
                        autoCapitalize="off"
                        onChange={(event) => {
                          const next = event.currentTarget.value;
                          setImportRawText(next);
                          setError(null);
                          setNotice(null);
                          if (
                            !importItemTitleTouched &&
                            importItemTitle.trim().length === 0 &&
                            next.trim().length > 0
                          ) {
                            setImportItemTitle(".env");
                          }
                        }}
                      />
                    </>
                  )}
                  <p className="text-2xs text-muted-foreground">
                    <T>
                      Selected variables are saved as concealed fields on one 1Password item and
                      authorized for this project.
                    </T>
                  </p>
                </div>
                {parsedImport !== null &&
                (parsedImport.entries.length > 0 || importSummaryNotes.length > 0) ? (
                  <div className="flex flex-col rounded-lg border border-border bg-background/60">
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 px-3 py-2">
                      <span className="text-xs font-medium text-foreground">
                        {selectableImportEntries.length === 0 ? (
                          <T>No importable variables found</T>
                        ) : (
                          <T>
                            <Var>{selectedImportCount}</Var> of{" "}
                            <Var>{selectableImportEntries.length}</Var> selected
                          </T>
                        )}
                      </span>
                      <div className="flex items-center gap-1.5">
                        {selectableImportEntries.length > 0 ? (
                          <Button
                            type="button"
                            size="xs"
                            variant="ghost"
                            disabled={saving}
                            onClick={() =>
                              setDeselectedKeys(
                                allSelectableChecked
                                  ? new Set(selectableImportEntries.map((entry) => entry.key))
                                  : new Set(),
                              )
                            }
                          >
                            {allSelectableChecked ? <T>Deselect all</T> : <T>Select all</T>}
                          </Button>
                        ) : null}
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          disabled={saving}
                          onClick={clearImportSelection}
                        >
                          <T>Clear</T>
                        </Button>
                      </div>
                    </div>
                    {parsedImport.entries.length > 0 ? (
                      <div className="max-h-56 divide-y divide-border/60 overflow-y-auto">
                        {parsedImport.entries.map((entry) => {
                          const checked = !entry.blocked && selectedImportKeys.has(entry.key);
                          const replacesExisting =
                            !entry.blocked && existingEnvVars.has(entry.envVar);
                          return (
                            <label
                              key={entry.key}
                              className={cn(
                                "flex items-center justify-between gap-2 px-3 py-2 text-xs",
                                entry.blocked
                                  ? "cursor-not-allowed opacity-60"
                                  : "cursor-pointer hover:bg-muted/30",
                              )}
                            >
                              <span className="flex min-w-0 items-center gap-2">
                                <Checkbox
                                  checked={checked}
                                  disabled={saving || entry.blocked}
                                  aria-label={entry.key}
                                  onCheckedChange={(nextChecked) => {
                                    setDeselectedKeys((prev) => {
                                      const next = new Set(prev);
                                      if (nextChecked) {
                                        next.delete(entry.key);
                                      } else {
                                        next.add(entry.key);
                                      }
                                      return next;
                                    });
                                  }}
                                />
                                <code className="truncate font-mono text-foreground">
                                  {entry.key}
                                </code>
                                {replacesExisting ? (
                                  <Badge variant="outline">
                                    <T>Updates existing</T>
                                  </Badge>
                                ) : null}
                                {entry.blocked ? (
                                  <Badge variant="secondary">
                                    <T>Blocked</T>
                                  </Badge>
                                ) : null}
                              </span>
                              <span
                                className="shrink-0 font-mono text-2xs tracking-widest text-muted-foreground"
                                aria-hidden
                              >
                                ••••••••
                              </span>
                            </label>
                          );
                        })}
                      </div>
                    ) : null}
                    {importSummaryNotes.length > 0 ? (
                      <p className="border-t border-border/60 px-3 py-2 text-2xs text-muted-foreground">
                        {importSummaryNotes.join(" · ")}
                      </p>
                    ) : null}
                  </div>
                ) : null}
              </>
            )}
            {mode !== "import" ? (
              <Input
                font="mono"
                aria-label={gt("Environment variable (optional)")}
                placeholder={gt("Environment variable (optional, e.g. AWS_ACCESS_KEY_ID)")}
                value={envVar}
                maxLength={128}
                disabled={saving}
                aria-invalid={!envVarValid || undefined}
                onChange={(event) => setEnvVar(event.currentTarget.value)}
              />
            ) : null}
            <label className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
              <span>
                <T>Automatically provide to agents, terminals, and Boats for this project</T>
              </span>
              <Switch
                checked={autoGrant}
                disabled={saving}
                aria-label={gt("Auto-use credential")}
                onCheckedChange={setAutoGrant}
              />
            </label>
            {error !== null ? (
              <p role="alert" className="text-xs text-destructive">
                {error}
              </p>
            ) : null}
            {notice !== null ? (
              <p role="status" className="text-xs text-muted-foreground">
                {notice}
              </p>
            ) : null}
            <Button
              type="submit"
              size="sm"
              disabled={
                mode === "import"
                  ? !canSubmitImport
                  : mode === "create"
                    ? !canSubmitCreate
                    : !canSubmitLink
              }
            >
              {mode === "import" ? (
                saving ? (
                  <T>Saving to 1Password…</T>
                ) : selectedImportCount === 1 ? (
                  <T>Save 1 secret to 1Password</T>
                ) : selectedImportCount > 1 ? (
                  <T>
                    Save <Var>{selectedImportCount}</Var> secrets to 1Password
                  </T>
                ) : (
                  <T>Import .env to 1Password</T>
                )
              ) : mode === "create" ? (
                <T>Save to 1Password</T>
              ) : (
                <T>Save credential</T>
              )}
            </Button>
          </form>
        </div>
      ) : syncedCredentials.length === 0 ? (
        <p className="px-4 py-3 text-xs text-muted-foreground">
          <T>Add a secret provider on this environment first.</T>
        </p>
      ) : null}
    </SettingsSection>
  );
}
