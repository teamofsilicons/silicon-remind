"use client";

/** Settings: who is signed in, whether the service is well, what Remind keeps, and a way to report a problem. */
import { useState } from "react";
import { Bot, UserRound } from "lucide-react";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Box, Facts, LoadingRows, Page, Row, Rows, Section, Tile } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { reads } from "@/lib/remind/queries";
import { EnvironmentBanner, useAction, useRead, useRemind } from "./common";
import styles from "./forms.module.css";

export function Settings({ accountsUrl }: { accountsUrl: string }) {
  const { identity, canManage } = useRemind();
  const health = useRead(reads.health());
  const me = identity.data;
  return (
    <Page title="Settings" banner={<EnvironmentBanner />}>
      <Section id="account" title="Account" description={canManage ? "You create and manage your own reminders." : "You read the reminders of your Silicons and of accounts that share with you."}>
        {identity.error ? <ErrorAlert error={identity.error} retry={() => void identity.refetch()} /> : !me ? <LoadingRows rows={1} /> : (
          <Rows>
            <Row lead={<Tile>{me.kind === "silicon" ? <Bot strokeWidth={2} /> : <UserRound strokeWidth={2} />}</Tile>} title={me.display_name} detail={me.id}>
              <ButtonLink href={accountsUrl} target="_blank" rel="noopener" variant="secondary" size="sm">Manage account</ButtonLink>
            </Row>
          </Rows>
        )}
      </Section>
      <Section id="service" title="Service">
        {health.error ? <ErrorAlert error={health.error} title="Remind is not ready" retry={() => void health.refetch()} /> : (
          <Rows>
            <Row title="Remind" detail={health.isPending ? "Checking" : "Keeping time and delivering"}>
              {health.isSuccess ? <Badge size="sm" tone="success">Ready</Badge> : null}
              <Button variant="ghost" size="sm" loading={health.isFetching} onClick={() => void health.refetch()}>Check again</Button>
            </Row>
          </Rows>
        )}
      </Section>
      <Section id="limits" title="Limits">
        <Box><Facts items={[["Reminders a Silicon keeps, archive included", "1,000"], ["Webhooks a Silicon keeps", "20"], ["Archived reminders stay for", "45 days"]]} /></Box>
      </Section>
      <Report />
    </Page>
  );
}

function Report() {
  const { act, busy, error } = useAction();
  const [message, setMessage] = useState("");
  const [pr, setPr] = useState("");
  const [receipt, setReceipt] = useState<{ id: string; status: string } | null>(null);
  return (
    <Section id="report" title="Report a problem" description="Say what happened and what you expected. Leave out keys and anything private in a reminder.">
      <Box>
        <form
          className={styles.form}
          onSubmit={event => {
            event.preventDefault();
            void act(async () => {
              setReceipt(await api.post("/reports", { message, ...(pr ? { pr } : {}) }));
              setMessage("");
              setPr("");
            }, "Report received");
          }}
        >
          {error ? <ErrorAlert error={error} /> : null}
          <Textarea label="What happened?" value={message} onChange={event => setMessage(event.target.value)} required maxLength={16384} rows={4} />
          <Input label="Related pull request (optional)" type="url" value={pr} onChange={event => setPr(event.target.value)} placeholder="https://github.com/teamofsilicons/silicon-remind/pull/123" />
          <div className={styles.buttons}><Button type="submit" loading={busy}>Send report</Button></div>
        </form>
        {receipt ? <p role="status">Report received. Its number is <span className="mono">{receipt.id}</span>.</p> : null}
      </Box>
    </Section>
  );
}
