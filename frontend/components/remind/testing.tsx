"use client";

/** Test environments: private copies of Remind to try things in, with their keys. */
import { useState } from "react";
import { FlaskConical, Plus } from "lucide-react";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Checkbox } from "@teamofsilicons/silicon-ui/checkbox";
import { CopyButton } from "@teamofsilicons/silicon-ui/copy-button";
import { Dialog, DialogContent } from "@teamofsilicons/silicon-ui/dialog";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { HoldToConfirm } from "@teamofsilicons/silicon-ui/hold-to-confirm";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Lead, LoadingRows, Page, Row, Rows, Tile } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { formatDate, formatRelative } from "@/lib/format";
import { reads } from "@/lib/remind/queries";
import { accountName, type Environment } from "@/lib/remind/types";
import { chooseEnvironment, EnvironmentBanner, More, useAction, useHydrated, usePages, useRemind, useSilicons } from "./common";
import styles from "./forms.module.css";

type Key = { name: string; key: string };

export function Testing() {
  const { scope, identity } = useRemind();
  const { act, busy, error } = useAction();
  const [retired, setRetired] = useState(false);
  const [creating, setCreating] = useState(false);
  const [shownKey, setShownKey] = useState<Key | null>(null);
  const [managedId, setManagedId] = useState<string | null>(null);
  const hydrated = useHydrated();
  const list = usePages<Environment>(reads.environments(retired));
  const silicons = useSilicons(scope);
  const manages = (environment: Environment) => environment.owner_uuid === identity.data?.uuid || silicons.items.some(silicon => silicon.uuid === environment.owner_uuid && silicon.relation === "custodian");
  const showKey = async (environment: Environment, change?: "key-rotations" | "restorations") => {
    const { key } = await (change ? api.post<Key>(`/test-environments/${environment.id}/${change}`, {}) : api.get<Key>(`/test-environments/${environment.id}/key`));
    setManagedId(null);
    setShownKey({ name: environment.name, key });
  };
  const managed = list.items.find(environment => environment.id === managedId);
  const newEnvironment = <Button size="sm" onClick={() => setCreating(true)}><Plus size={16} strokeWidth={2} aria-hidden="true" />New environment</Button>;

  if (list.error?.code === "test_environments_unavailable") {
    return <Page title="Test environments"><EmptyState icon={<FlaskConical />} title="Not on this deployment" description="Test environments are turned off here. Your reminders are not affected." /></Page>;
  }
  return (
    <Page title="Test environments" actions={newEnvironment} banner={<EnvironmentBanner />}>
      <Lead>Try reminders and deliveries without touching Production. Each account can have five active; a retired one can be restored for 30 days.</Lead>
      <Checkbox className={styles.flush} label="Include retired environments" checked={retired} onCheckedChange={on => setRetired(on === true)} />
      {error ? <ErrorAlert error={error} /> : null}
      {list.error ? <ErrorAlert error={list.error} retry={() => void list.refetch()} /> : list.isPending || !hydrated ? <LoadingRows /> : list.items.length ? (
        <Rows label="Test environments">
          {list.items.map(environment => (
            <Row
              key={environment.id}
              wide
              lead={<Tile><FlaskConical strokeWidth={2} /></Tile>}
              title={<h2>{environment.name}</h2>}
              detail={[environment.description, accountName(environment.owner), environment.deleted_at ? `Restore before ${formatDate(environment.purge_after)}` : `Active ${formatRelative(environment.last_activity_at)}`].filter(Boolean).join(" · ")}
            >
              {environment.deleted_at ? (
                manages(environment) ? <Button size="sm" variant="secondary" loading={busy} onClick={() => void act(() => showKey(environment, "restorations"), "Environment restored with a new key")}>Restore environment</Button> : <Badge size="sm">Retired</Badge>
              ) : (
                <>
                  {scope === environment.id ? <Badge size="sm" tone="info">In use</Badge> : null}
                  <Button size="sm" variant="secondary" disabled={busy} onClick={() => void act(() => chooseEnvironment(environment.id), "Environment selected")}>{scope === environment.id ? "Refresh selection" : "Use environment"}</Button>
                  {manages(environment)
                    ? <Button size="sm" variant="ghost" disabled={busy} onClick={() => setManagedId(environment.id)}>Manage</Button>
                    : <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => showKey(environment), "Key revealed")}>Reveal key</Button>}
                </>
              )}
            </Row>
          ))}
        </Rows>
      ) : <EmptyState icon={<FlaskConical />} title="No test environments" description="Create one to try schedules and deliveries on their own." />}
      <More list={list}>More environments</More>
      <More list={silicons}>Check more of your Silicons</More>

      <Dialog open={managed !== undefined} onOpenChange={open => { if (!open) setManagedId(null); }}>
        {managed ? (
          <DialogContent className={styles.wide} title={`Manage ${managed.name}`}>
            <div className={styles.form}>
              {error ? <ErrorAlert error={error} /> : null}
              <Rows label={`Manage ${managed.name}`}>
                <Row wide title="Key" detail="Whoever holds it can use this environment.">
                  <Button size="sm" variant="secondary" disabled={busy} onClick={() => void act(() => showKey(managed), "Key revealed")}>Reveal key</Button>
                </Row>
                <Row wide title="Rotate the key" detail="The old key stops working at once. Refresh the selection to use the new one here.">
                  <HoldToConfirm label="Hold to rotate key" confirmedLabel="Rotated" tone="neutral" disabled={busy} onConfirm={() => void act(() => showKey(managed, "key-rotations"), "Key rotated")} />
                </Row>
                {scope === managed.id ? (
                  <Row wide title="Clear its data" detail="Removes its reminders, delivery history and webhooks for good.">
                    <HoldToConfirm label="Hold to clear" confirmedLabel="Cleared" tone="danger" disabled={busy} onConfirm={() => void act(() => api.post("/testing-environment/cleanings", {}), "Test data cleared")} />
                  </Row>
                ) : null}
                <Row wide title="Retire it" detail="It can be restored for 30 days.">
                  <HoldToConfirm
                    label="Hold to retire"
                    confirmedLabel="Retired"
                    tone="danger"
                    disabled={busy}
                    onConfirm={() => void act(async () => {
                      await api.delete(`/test-environments/${managed.id}`);
                      setManagedId(null);
                      if (scope === managed.id) await chooseEnvironment(null);
                    }, "Environment retired")}
                  />
                </Row>
              </Rows>
            </div>
          </DialogContent>
        ) : null}
      </Dialog>
      <Dialog open={creating} onOpenChange={setCreating}>
        <DialogContent title="New test environment" description="Give it a name you will recognize.">
          <CreateEnvironment onCancel={() => setCreating(false)} onCreated={key => { setCreating(false); setShownKey(key); }} />
        </DialogContent>
      </Dialog>
      <Dialog open={shownKey !== null} onOpenChange={open => { if (!open) setShownKey(null); }}>
        {shownKey ? (
          <DialogContent title={`Key for ${shownKey.name}`} description="Whoever holds this key can use the environment. Keep it private.">
            <div className={styles.form}>
              <p className={styles.key}>{shownKey.key}</p>
              <div className={styles.buttons}>
                <CopyButton value={shownKey.key} label="Copy key" />
                <Button onClick={() => setShownKey(null)}>Done</Button>
              </div>
            </div>
          </DialogContent>
        ) : null}
      </Dialog>
    </Page>
  );
}

function CreateEnvironment({ onCreated, onCancel }: { onCreated: (key: Key) => void; onCancel: () => void }) {
  const { act, busy, error } = useAction();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  return (
    <form
      className={styles.form}
      onSubmit={event => {
        event.preventDefault();
        void act(async () => {
          const created = await api.post<{ environment: Environment; key: string }>("/test-environments", { name, description: description || null });
          onCreated({ name: created.environment.name, key: created.key });
        }, "Environment created");
      }}
    >
      {error ? <ErrorAlert error={error} /> : null}
      <Input label="Environment name" value={name} onChange={event => setName(event.target.value)} required maxLength={100} />
      <Input label="Description" value={description} onChange={event => setDescription(event.target.value)} maxLength={10000} />
      <div className={styles.buttons}>
        <Button type="button" variant="ghost" onClick={onCancel}>Cancel</Button>
        <Button type="submit" loading={busy}>Create environment</Button>
      </div>
    </form>
  );
}
