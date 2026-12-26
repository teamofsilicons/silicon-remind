"use client";

/** Delivery: Silicon Ting, where due reminders arrive, and webhooks that receive a copy. */
import { useState } from "react";
import { Plus, Send, Webhook } from "lucide-react";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Dialog, DialogContent } from "@teamofsilicons/silicon-ui/dialog";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { HoldToConfirm } from "@teamofsilicons/silicon-ui/hold-to-confirm";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Lead, LoadingRows, Page, Row, Rows, Section, Tile } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { formatDate } from "@/lib/format";
import { reads } from "@/lib/remind/queries";
import { EnvironmentBanner, useAction, useRead, useReaderZone, useRemind } from "./common";
import styles from "./forms.module.css";

export function Webhooks({ tingUrl }: { tingUrl: string }) {
  const { scope, identity, canManage } = useRemind();
  const { act, busy, error } = useAction();
  const [adding, setAdding] = useState(false);
  const zone = useReaderZone();
  const list = useRead(reads.webhooks(scope));
  const ting = useRead(reads.ting(scope), canManage);
  const add = canManage ? <Button size="sm" variant="secondary" onClick={() => setAdding(true)}><Plus size={16} strokeWidth={2} aria-hidden="true" />New webhook</Button> : undefined;

  return (
    <Page title="Delivery" banner={<EnvironmentBanner />}>
      <Lead>Due reminders arrive in the Silicon’s Ting inbox. A webhook sends a copy to your own endpoint as well.</Lead>
      {identity.error ? <ErrorAlert error={identity.error} /> : null}
      {error ? <ErrorAlert error={error} /> : null}
      {canManage ? (
        <Section id="ting" title="Silicon Ting">
          {ting.error ? <ErrorAlert error={ting.error} retry={() => void ting.refetch()} /> : !ting.data ? <LoadingRows rows={1} /> : (
            <Rows>
              <Row
                wide
                lead={<Tile><Send strokeWidth={2} /></Tile>}
                title={ting.data.simulated ? "Simulated in this test environment" : !ting.data.configured ? "Not available on this deployment" : ting.data.registered_at ? "Connected" : "Not connected yet"}
                detail={ting.data.simulated ? "Nothing leaves Remind here." : !ting.data.configured ? "Use a webhook to receive reminders." : ting.data.registered_at ? `Since ${zone ? formatDate(ting.data.registered_at, zone) : "…"}. Preferences are kept in Ting.` : "Connect to receive due reminders."}
              >
                {ting.data.configured && !ting.data.simulated ? (
                  <>
                    <ButtonLink href={tingUrl} target="_blank" rel="noopener" variant="ghost" size="sm">Open Ting</ButtonLink>
                    <Button size="sm" variant={ting.data.registered_at ? "secondary" : "primary"} loading={busy} onClick={() => void act(() => api.put("/ting"), "Ting connected")}>{ting.data.registered_at ? "Reconnect Ting" : "Connect Ting"}</Button>
                  </>
                ) : null}
              </Row>
            </Rows>
          )}
        </Section>
      ) : null}
      <Section id="webhooks" title="Webhooks" count={list.data?.items.length} actions={list.data?.items.length ? add : undefined}>
        {list.error ? <ErrorAlert error={list.error} retry={() => void list.refetch()} /> : !list.data ? <LoadingRows rows={2} /> : list.data.items.length ? (
          <Rows label="Webhooks">
            {list.data.items.map(hook => (
              <Row key={hook.id} wide lead={<Tile><Webhook strokeWidth={2} /></Tile>} title={hook.endpoint_url} detail={`${hook.silicon_id} · Updated ${zone ? formatDate(hook.updated_at, zone) : "…"}`}>
                {canManage && identity.data?.uuid === hook.owner?.uuid ? <HoldToConfirm label="Hold to remove" confirmedLabel="Removed" tone="danger" disabled={busy} onConfirm={() => void act(() => api.delete(`/webhooks/${hook.id}`), "Webhook removed")} /> : <Badge size="sm">View only</Badge>}
              </Row>
            ))}
          </Rows>
        ) : <EmptyState icon={<Webhook />} title="No webhooks" description={canManage ? "Add an HTTPS endpoint to receive a signed copy of every due reminder." : "The webhooks of the Silicons you can read appear here."} action={add} />}
      </Section>
      <Dialog open={adding} onOpenChange={setAdding}>
        <DialogContent title="New webhook" description="Remind posts every due reminder to this address, beside Ting.">
          <AddWebhook onDone={() => setAdding(false)} />
        </DialogContent>
      </Dialog>
    </Page>
  );
}

function AddWebhook({ onDone }: { onDone: () => void }) {
  const { act, busy, error } = useAction();
  const [url, setUrl] = useState("");
  const [secret, setSecret] = useState("");
  return (
    <form
      className={styles.form}
      onSubmit={event => {
        event.preventDefault();
        void act(() => api.post("/webhooks", { endpoint_url: url, ...(secret ? { signing_secret: secret } : {}) }), "Webhook added").then(ok => { if (ok) onDone(); });
      }}
    >
      {error ? <ErrorAlert error={error} /> : null}
      <Input label="Destination URL" type="url" placeholder="https://your-service.example/reminders" value={url} onChange={event => setUrl(event.target.value)} description="A public HTTPS address in Production." required />
      <Input label="Signing secret (optional)" type="password" value={secret} onChange={event => setSecret(event.target.value)} autoComplete="new-password" maxLength={4096} description="Remind signs each delivery with it. It is stored encrypted and never shown again." />
      <div className={styles.buttons}>
        <Button type="button" variant="ghost" onClick={onDone}>Cancel</Button>
        <Button type="submit" loading={busy}>Add webhook</Button>
      </div>
    </form>
  );
}
