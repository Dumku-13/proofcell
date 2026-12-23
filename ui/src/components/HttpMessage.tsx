/** A request or response as it went over the wire. Text only: it may be hostile. */
import { CheckIcon, CopyIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { segments } from "../lib/proof";
import { clip, reveal } from "../lib/text";
import { messageText, shownBody, type Message } from "../lib/wire";
import { cx } from "./ui";

const PREVIEW = 16_000;

export function HttpMessage({
  title,
  message,
  note,
  needles = [],
  maxHeight = "26rem",
}: {
  title: string;
  message: Message;
  note?: string | undefined;
  /** Substrings to mark as proof. */
  needles?: string[];
  maxHeight?: string;
}) {
  const [all, setAll] = useState(false);
  const [copied, setCopied] = useState(false);
  const whole = shownBody(message);
  const body = all ? { text: whole, clipped: false } : clip(whole, PREVIEW);

  const copy = () => {
    void navigator.clipboard.writeText(messageText(message)).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };

  return (
    <figure className="flex min-w-0 flex-col rounded-md border border-line bg-bg">
      <figcaption className="flex items-center justify-between gap-2 border-b border-line px-2.5 py-1">
        <span className="text-sm font-medium">
          {title}
          {note && <span className="ml-2 font-normal text-ink-3">{note}</span>}
        </span>
        <button type="button" className="btn btn-quiet min-h-6 px-1.5" onClick={copy}>
          {copied ? <CheckIcon aria-hidden /> : <CopyIcon aria-hidden />}
          <span className="sr-only">{`Copy ${title.toLowerCase()}`}</span>
          <span aria-live="polite" className="sr-only">
            {copied ? "Copied" : ""}
          </span>
        </button>
      </figcaption>
      <pre
        tabIndex={0}
        className="overflow-auto whitespace-pre-wrap p-2.5 text-xs leading-5 [overflow-wrap:anywhere]"
        style={{ maxHeight }}
      >
        <Marked text={reveal(message.start)} needles={needles} className="font-semibold" />
        {"\n"}
        {message.headers.map(([name, value], i) => (
          <span key={i}>
            <span className="text-ink-3">{reveal(name)}: </span>
            <Marked text={reveal(value)} needles={needles} className="text-ink-2" />
            {"\n"}
          </span>
        ))}
        {body.text && (
          <>
            {"\n"}
            <Marked text={reveal(body.text)} needles={needles} />
          </>
        )}
      </pre>
      {body.clipped && (
        <button type="button" className="btn btn-quiet m-1 self-start" onClick={() => setAll(true)}>
          Show all {message.body.length.toLocaleString("en-US")} characters
        </button>
      )}
    </figure>
  );
}

function Marked({ text, needles, className }: { text: string; needles: string[]; className?: string }) {
  return (
    <span className={className}>
      {segments(text, needles).map((segment, i) =>
        segment.hit ? (
          <mark key={i} className={cx("rounded-[2px] bg-high/25 px-px font-semibold text-high underline decoration-high")}>
            {segment.text}
          </mark>
        ) : (
          segment.text
        ),
      )}
    </span>
  );
}
