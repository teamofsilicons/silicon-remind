/** An address under a section that does not exist, said inside the shell. */
import { SearchX } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Problem } from "@/components/foundation/feedback/problem";
import { appConfig } from "@/lib/app.config";

export default function WorkspaceNotFound() {
  return (
    <Problem icon={<SearchX strokeWidth={2} />} title="This is not here" actions={<ButtonLink href={appConfig.home}>{`Back to ${appConfig.nav[0]?.label}`}</ButtonLink>}>
      It may have been archived, or it was never shared with your account. If someone shared it with you, ask them to check the c: or si: id they used.
    </Problem>
  );
}
