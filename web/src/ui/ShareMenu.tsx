// Share, in the top bar: sends the twin open to someone. The system's share sheet (WhatsApp, Mail,
// AirDrop... whatever this computer offers) gets the file; WhatsApp gets it as a message they open
// with Open ▸ From the clipboard; or the text is copied to paste anywhere. The engine writes the twin
// when the menu opens, so each click acts at once (browsers only share and open windows on a click).

import { ActionIcon, Button, Menu, Tooltip } from "@mantine/core";
import { useState } from "react";
import { IconBrandWhatsapp, IconCopy, IconShare } from "@tabler/icons-react";
import { MAX_MESSAGE, shareMessage, shareName, whatsappLink } from "../share";
import { status, twinText, type State } from "../store";

/** `compact`: just the icon, for a narrow top bar. */
export function ShareMenu({ state, compact }: { state: State; compact?: boolean }) {
  const [text, setText] = useState<string>();
  const [opened, setOpened] = useState(false);
  const name = shareName(state.file);
  const file = () => new File([text ?? ""], name, { type: "application/yaml" });
  const sheet = typeof navigator.canShare === "function" && navigator.canShare({ files: [new File([""], name)] });

  const system = async () => {
    try {
      await navigator.share({ files: [file()], title: name });
      status(`Sent ${name}.`, "ok");
    } catch (e) {
      if ((e as Error).name !== "AbortError") status(`Could not share: ${(e as Error).message}`, "bad");
    }
  };

  const whatsapp = () => {
    if (!text) return;
    const message = shareMessage(name, text);
    if (message.length <= MAX_MESSAGE) {
      window.open(whatsappLink(message), "_blank", "noopener");
      status(`WhatsApp opened with ${name} written: pick who gets it.`, "ok");
      return;
    }
    // Too long for a chat link: the file is downloaded and WhatsApp opens to attach it.
    const a = document.createElement("a");
    a.href = URL.createObjectURL(file());
    a.download = name;
    a.click();
    URL.revokeObjectURL(a.href);
    window.open(whatsappLink(`agrotwin twin “${name}” (attached). Open it in agrotwin with Open ▸ From this computer.`), "_blank", "noopener");
    status(`Downloaded ${name}: attach it in the WhatsApp chat that opened.`, "ok");
  };

  const copy = async () => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(shareMessage(name, text));
      status(`Copied ${name} as text: paste it in any chat or mail.`, "ok");
    } catch (e) {
      status(`Could not copy: ${(e as Error).message}`, "bad");
    }
  };

  return (
    <Menu
      position="bottom-start"
      shadow="md"
      width={240}
      opened={opened}
      onChange={setOpened}
      onOpen={() => {
        setText(undefined);
        void twinText().then(setText);
      }}
    >
      <Menu.Target>
        <Tooltip label="Send this twin to someone: WhatsApp, mail, or as text" openDelay={300} disabled={opened}>
          {compact ? (
            <ActionIcon variant="subtle" color="gray" size="lg" disabled={!state.graph.nodes.length} aria-label="Share" style={{ flexShrink: 0 }}>
              <IconShare size={18} />
            </ActionIcon>
          ) : (
            <Button
              variant="subtle"
              color="gray"
              size="compact-sm"
              leftSection={<IconShare size={16} />}
              disabled={!state.graph.nodes.length}
            >
              Share
            </Button>
          )}
        </Tooltip>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Label>{name}</Menu.Label>
        {sheet && (
          <Menu.Item leftSection={<IconShare size={16} />} disabled={!text} onClick={() => void system()}>
            Send the file…
          </Menu.Item>
        )}
        <Menu.Item leftSection={<IconBrandWhatsapp size={16} color="#25D366" />} disabled={!text} onClick={whatsapp}>
          WhatsApp
        </Menu.Item>
        <Menu.Item leftSection={<IconCopy size={16} />} disabled={!text} onClick={() => void copy()}>
          Copy as text
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}
