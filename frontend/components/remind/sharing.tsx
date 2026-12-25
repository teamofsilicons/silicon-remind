"use client";

/** Silicons & sharing: whose reminders this account reads, who may read its Silicons' reminders, and who may offer theirs. */
import { useState, type FormEvent, type ReactNode } from "react";
import { Bot, UserRound, UsersRound } from "lucide-react";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { HoldToConfirm } from "@teamofsilicons/silicon-ui/hold-to-confirm";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { Select } from "@teamofsilicons/silicon-ui/select";
import Link from "next/link";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Box, Lead, LoadingRows, Page, Row, Rows, Section, Tile } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { plural } from "@/lib/format";
import { parseAccountId } from "@/lib/ids";
import { reads } from "@/lib/remind/queries";
import { accountName, type Account, type Silicon } from "@/lib/remind/types";
import { EnvironmentBanner, More, useAction, useRead, useRemind, useSilicons } from "./common";
import styles from "./forms.module.css";

const RELATION: Record<Silicon["relation"], string> = { self: "You", custodian: "You look after this Silicon", sibling: "Same custodian as you", shared: "Shared with you" };

const Who = ({ account }: { account: Account }) => <Tile>{account.id?.startsWith("si:") ? <Bot strokeWidth={2} /> : <UserRound strokeWidth={2} />}</Tile>;

/** Accounts on a list, each removable, over a field that adds one by its id. */
function AccountList({ id, title, description, label, add, remove, empty, accounts, error, path, silicon }: {
  id: string; title: string; description: ReactNode; label: string; add: string; remove: string; empty: string;
  accounts: Account[] | undefined; error: Parameters<typeof ErrorAlert>[0]["error"] | null; path: string; silicon: string;
}) {
  const { act, busy, error: failure } = useAction();
  const [typed, setTyped] = useState("");
  const [problem, setProblem] = useState<string>();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const parsed = parseAccountId(typed);
    setProblem(parsed.ok ? undefined : parsed.message);
    if (parsed.ok) void act(() => api.post(path, { id: parsed.value.id, silicon_id: silicon }), `${parsed.value.id} added`).then(ok => { if (ok) setTyped(""); });
  };
  return (
    <Section id={id} title={title} count={accounts?.length} description={description}>
      {error ? <ErrorAlert error={error} /> : null}
      <Box>
        <form className={styles.inline} onSubmit={submit} noValidate>
          <Input label={label} placeholder="c:ada or si:scout" value={typed} onChange={event => { setTyped(event.target.value); setProblem(undefined); }} error={problem} autoCapitalize="none" autoComplete="off" spellCheck={false} />
          <Button type="submit" loading={busy}>{add}</Button>
        </form>
        {failure ? <ErrorAlert error={failure} /> : null}
        {accounts && !accounts.length ? <p className={styles.muted}>{empty}</p> : null}
      </Box>
      {accounts?.length ? (
        <Rows label={title}>
          {accounts.map(account => (
            <Row key={account.uuid} lead={<Who account={account} />} title={accountName(account)}>
              <HoldToConfirm label={remove} confirmedLabel="Removed" tone="danger" disabled={busy} onConfirm={() => void act(() => api.delete(`${path}/${encodeURIComponent(account.uuid)}`, { query: { silicon_id: silicon } }), `${accountName(account)} removed`)} />
            </Row>
          ))}
        </Rows>
      ) : null}
    </Section>
  );
}

export function Sharing() {
  const { scope } = useRemind();
  const [chosen, setChosen] = useState("");
  const silicons = useSilicons(scope);
  const production = scope === "production";
  const managed = silicons.items.filter(item => item.relation === "self" || item.relation === "custodian");
  const silicon = managed.find(item => item.uuid === chosen) ?? managed[0];
  const viewers = useRead(reads.viewers(), production);
  const allowed = useRead(reads.allowed(silicon?.uuid ?? ""), production && !!silicon);
  const name = silicon?.display_name || silicon?.silicon_id;

  return (
    <Page title="Silicons & sharing" banner={<EnvironmentBanner />}>
      <Lead>Whose reminders you can read, and exactly who can read yours. Viewers see reminders and their delivery history; only the Silicon itself changes them.</Lead>
      {silicons.error ? <ErrorAlert error={silicons.error} retry={() => void silicons.refetch()} /> : null}
      <Section id="silicons" title="Silicons" count={silicons.items.length}>
        {silicons.isPending ? <LoadingRows /> : silicons.items.length ? (
          <Rows label="Silicons">
            {silicons.items.map(item => (
              <Row key={item.uuid} lead={<Tile><Bot strokeWidth={2} /></Tile>} title={item.display_name || item.silicon_id} detail={`${item.silicon_id} · ${RELATION[item.relation]} · ${plural(item.reminder_count, "reminder")}`}>
                <ButtonLink as={Link} href={`/reminders?silicon=${encodeURIComponent(item.uuid)}`} variant="secondary" size="sm" aria-label={`View reminders of ${item.display_name || item.silicon_id}`}>View reminders</ButtonLink>
              </Row>
            ))}
          </Rows>
        ) : <EmptyState icon={<UsersRound />} title="No Silicons yet" description="The Silicons you look after, and those that share with you, appear here." />}
        <More list={silicons}>More Silicons</More>
      </Section>
      {production ? (
        <>
          {silicon ? (
            <>
              {managed.length > 1 ? <div className={styles.chooser}><Select label="Manage sharing for" value={silicon.uuid} onValueChange={setChosen} options={managed.map(item => ({ value: item.uuid, label: item.display_name || item.silicon_id }))} /></div> : null}
              <AccountList key={`viewers-${silicon.uuid}`} id="viewers" title="Viewers" description={`Accounts that can read ${name}’s reminders and delivery history.`} label="Account to share with" add="Add viewer" remove="Hold to remove" empty="Nobody else can read these reminders." path="/viewers" silicon={silicon.uuid} accounts={viewers.data?.granted.filter(grant => grant.owner.uuid === silicon.uuid).map(grant => grant.viewer)} error={viewers.error} />
              <AccountList key={`allowed-${silicon.uuid}`} id="allowed" title="Allowed accounts" description={`Accounts outside ${name}’s circle need this permission before they can share their reminders with it.`} label="Account allowed to share" add="Allow account" remove="Hold to disallow" empty="No outside account may share with this Silicon." path="/allowed-accounts" silicon={silicon.uuid} accounts={allowed.data?.items.map(item => item.allowed)} error={allowed.error} />
            </>
          ) : null}
          {viewers.data?.received.length ? (
            <Section id="received" title="Shared with you" count={viewers.data.received.length}>
              <Rows label="Shared with you">
                {viewers.data.received.map(grant => <Row key={grant.id} lead={<Who account={grant.owner} />} title={accountName(grant.owner)} detail="You can read its reminders and delivery history" />)}
              </Rows>
            </Section>
          ) : null}
        </>
      ) : <Box><p className={styles.muted}>Viewers and allowed accounts are managed in Production. Go back to Production to change them.</p></Box>}
    </Page>
  );
}
