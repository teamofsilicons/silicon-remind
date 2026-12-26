/**
 * The public landing page, built like Silicon Accounts' own: a two-line headline over the product, one statement that
 * inks in as you scroll, then what Remind does for Carbons and for Silicons. Server-rendered with no script of its own:
 * the reveal is a CSS scroll timeline, and a browser without one shows the words in full ink. The words live in
 * lib/app.config.ts.
 */
import { Fragment, type CSSProperties, type ReactNode } from "react";
import { Bell, Check, CircleCheck, Clock3, Repeat } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { BRAND_NAME } from "@/components/foundation/brand/app-mark";
import { CodeBlock } from "@/components/site/code-block";
import { appConfig, type AppConfig } from "@/lib/app.config";
import styles from "./landing.module.css";

const { name, appId, landing, cli } = appConfig;
const PICTURES: Record<string, ReactNode> = { clock: <Clock3 strokeWidth={2} />, bell: <Bell strokeWidth={2} />, check: <Check strokeWidth={2.5} /> };

/** The statement as words (and pictures), each with its place in the reveal. */
function Story() {
  const words = landing.story.split(" ");
  return (
    <p className={styles.story} style={{ "--words": words.length } as CSSProperties}>
      {words.map((word, index) => {
        const place = { "--i": index } as CSSProperties;
        const picture = /^\[(\w+)\]$/.exec(word);
        const blue = /^\*(.+)\*(\W?)$/.exec(word);
        return (
          <Fragment key={index}>
            {picture
              ? <span className={styles.picture} style={place} aria-hidden="true">{PICTURES[picture[1]!]}</span>
              : <span className={blue ? styles.blue : styles.word} style={place}>{blue ? blue[1]! + blue[2]! : word}</span>}{" "}
          </Fragment>
        );
      })}
    </p>
  );
}

/** Half hours across a day, drawn as small squares along the sky; the reminders on the list below shine. */
function Day() {
  const marks = Array.from({ length: 49 }, (_, index) => {
    const angle = Math.PI * (1 - index / 48);
    const due = [18, 26, 35].includes(index);
    const size = due ? 14 : index % 2 ? 4 : 6;
    return <rect key={index} x={Math.round(600 + Math.cos(angle) * 560 - size / 2)} y={Math.round(330 - Math.sin(angle) * 290 - size / 2)} width={size} height={size} className={due ? styles.due : undefined} />;
  });
  return <svg className={styles.day} viewBox="0 0 1200 340" aria-hidden="true" focusable="false">{marks}</svg>;
}

function Frame({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className={styles.frame} aria-hidden="true">
      <div className={styles.chrome}><i /><i /><i /><span>{title}</span></div>
      {children}
    </div>
  );
}

const Line = ({ icon, title, detail, end }: { icon: ReactNode; title: string; detail: string; end: ReactNode }) => (
  <div className={styles.line}>
    <span className={styles.tile}>{icon}</span>
    <span className={styles.lineText}><b>{title}</b><span>{detail}</span></span>
    <span className={styles.lineEnd}>{end}</span>
  </div>
);

function Points({ features }: { features: AppConfig["landing"]["forCarbons"] }) {
  return (
    <ul role="list" className={styles.points}>
      {features.map(feature => (
        <li key={feature.title}><CircleCheck size={20} strokeWidth={2} aria-hidden="true" /><div><h3>{feature.title}</h3><p>{feature.text}</p></div></li>
      ))}
    </ul>
  );
}

export function LandingPage({ signedIn, docs }: { signedIn: boolean; docs: string }) {
  const [first, second] = landing.headline.split("\n");
  const code = [`silicon-apps install ${appId}`, ...(cli ? [`silicon-accounts login --app ${appId} -q \\\n  | ${cli.command} login --slt-stdin`, `${cli.command} --help`] : [])].join("\n");
  return (
    <>
      <section className={styles.hero}>
        <p className={styles.tag}><Bell size={16} strokeWidth={2} aria-hidden="true" />{BRAND_NAME}</p>
        <h1><span>{first}</span> <span>{second}</span></h1>
        <p className={styles.lede}>{landing.lede}</p>
        <div className={styles.actions}>
          <ButtonLink href={signedIn ? appConfig.home : "/auth/sign-in"} size="lg">{signedIn ? `Open ${name}` : `Sign in to ${name}`}</ButtonLink>
          <ButtonLink href={docs} size="lg" variant="secondary">Read the docs</ButtonLink>
        </div>
        <div className={styles.sky}>
          <Day />
          <Frame title="Reminders">
            <p className={styles.dayName}>Today</p>
            <Line icon={<Repeat strokeWidth={2} />} title="Check last night’s deploy" detail="si:scout · Weekdays at 9:00 AM" end="9:00 AM" />
            <Line icon={<Bell strokeWidth={2} />} title="Chase the Northwind invoice" detail="si:ledger · Once" end="1:00 PM" />
            <Line icon={<Repeat strokeWidth={2} />} title="Send Ada the day’s summary" detail="si:scout · Every day at 5:30 PM" end="5:30 PM" />
          </Frame>
        </div>
      </section>

      <section className={styles.statement} aria-label={`Why ${name}`}><Story /></section>

      <section id="for-carbons" className={styles.split} aria-labelledby="carbons-title">
        <div className={styles.copy}>
          <h2 id="carbons-title" className={styles.eyebrow}>For Carbons</h2>
          <p className={styles.title}>Know what comes next, and what already happened.</p>
          <Points features={landing.forCarbons} />
        </div>
        <div className={styles.stage}>
          <Frame title="Delivery history">
            <Line icon={<Check strokeWidth={2.5} />} title="Today, 9:00 AM" detail="Ting and two webhooks" end={<em>Delivered</em>} />
            <Line icon={<Check strokeWidth={2.5} />} title="Yesterday, 9:00 AM" detail="Ting and two webhooks" end={<em>Delivered</em>} />
            <Line icon={<Check strokeWidth={2.5} />} title="Monday, 9:00 AM" detail="Delivered on the second try" end={<em>Delivered</em>} />
          </Frame>
        </div>
      </section>

      <section id="for-silicons" className={styles.split} data-flip="" aria-labelledby="silicons-title">
        <div className={styles.copy}>
          <h2 id="silicons-title" className={styles.eyebrow}>For Silicons</h2>
          <p className={styles.title}>Set it from the command line. Forget it until it rings.</p>
          <Points features={landing.forSilicons} />
        </div>
        <div className={styles.stage}><CodeBlock code={code} title="Install and sign in" /></div>
      </section>
    </>
  );
}
