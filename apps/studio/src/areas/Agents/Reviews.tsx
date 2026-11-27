/**
 * Agents → Reviews: an agent's `review request` shows here as a card with the
 * render and its message. Approve / Request changes (+ note) → `review decide`.
 */
import { useState } from "react";
import { relativeTime } from "../../lib/format";
import { navigate } from "../../lib/router";
import { toast, useServer } from "../../lib/store";
import { openProject, openScene } from "../../lib/sync";
import { Badge, Button, Empty, Field, GridLoader, IconButton, Segmented, TextArea } from "../../ui";
import { firstLine, toastError } from "../../shell/feedback";
import { decideReview, loadReviews, sortedReviews, useReviews, type Review } from "../../shell/reviews";

const STATUS: Record<Review["status"], { label: string; tone: "accent" | "ok" | "warn" | "neutral" }> = {
  pending: { label: "Waiting for you", tone: "accent" },
  approved: { label: "Approved", tone: "ok" },
  changes: { label: "Changes requested", tone: "warn" },
  other: { label: "", tone: "neutral" },
};

function ReviewCard({ review, projectName }: { review: Review; projectName?: string }) {
  const sessions = useServer((s) => s.sessions);
  const [mode, setMode] = useState<"idle" | "note">("idle");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState<"approve" | "changes" | null>(null);
  const [imgBroken, setImgBroken] = useState(false);
  const color = review.color ?? sessions.find((s) => s.id === review.session || s.name === review.author)?.color ?? "var(--text-3)";
  const st = STATUS[review.status];

  const decide = async (decision: "approve" | "changes") => {
    if (decision === "changes" && mode !== "note") {
      setMode("note");
      return;
    }
    setBusy(decision);
    try {
      const text = await decideReview(review, decision, note.trim() || undefined);
      toast(firstLine(text, decision === "approve" ? "Approved" : "Changes requested"), { tone: "ok" });
      setMode("idle");
      setNote("");
    } catch (err) {
      toastError(err, "Could not send the decision");
    } finally {
      setBusy(null);
    }
  };

  const open = async () => {
    await openProject(review.project);
    if (review.scene) await openScene(review.scene, review.frame);
    navigate("studio");
  };

  return (
    <article className="ag-review" data-status={review.status} aria-label={`Review: ${review.message || review.scene || review.id}`}>
      <div className="ag-review__media">
        {review.image && !imgBroken ? (
          <img src={review.image} alt={`Render of ${review.scene ?? "the scene"} at frame ${review.frame}`} loading="lazy" onError={() => setImgBroken(true)} draggable={false} />
        ) : (
          <span className="ag-review__noimg">No render</span>
        )}
      </div>
      <div className="ag-review__body">
        <div className="ag-review__meta">
          <span className="ag-review__dot" style={{ background: color }} aria-hidden="true" />
          <span className="ag-review__who">{review.author ?? "Agent"}</span>
          <button type="button" className="ag-link" onClick={() => void open()}>
            {projectName ? `${projectName} · ` : ""}
            {review.scene ?? "scene"}
            <span className="mono"> f{review.frame}</span>
          </button>
          {review.created != null && <span className="ag-review__time">{relativeTime(review.created)}</span>}
          <span className="ag-toolbar__spacer" />
          <Badge tone={st.tone}>{st.label || review.rawStatus}</Badge>
        </div>
        {review.message ? <p className="ag-review__msg selectable">{review.message}</p> : <p className="ag-review__msg" data-muted="">No message.</p>}
        {review.note && review.status !== "pending" && <p className="ag-review__note selectable">“{review.note}”</p>}
        {review.status === "pending" && (
          <>
            {mode === "note" && (
              <Field label="What should change?">
                <TextArea
                  data-autofocus=""
                  autoFocus
                  autoResize
                  maxRows={6}
                  value={note}
                  placeholder="The run reads well, but the hair should trail more…"
                  onChange={(e) => setNote(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void decide("changes");
                    if (e.key === "Escape") setMode("idle");
                  }}
                />
              </Field>
            )}
            <div className="ag-review__actions">
              <Button size="sm" variant="accent" icon="check" loading={busy === "approve"} disabled={busy !== null} onClick={() => void decide("approve")}>
                Approve
              </Button>
              <Button size="sm" variant="secondary" icon="comment" loading={busy === "changes"} disabled={busy !== null || (mode === "note" && !note.trim())} onClick={() => void decide("changes")}>
                {mode === "note" ? "Send changes" : "Request changes"}
              </Button>
              {mode === "note" && (
                <Button size="sm" variant="ghost" onClick={() => setMode("idle")}>
                  Cancel
                </Button>
              )}
            </div>
          </>
        )}
      </div>
    </article>
  );
}

/** Reviews tab. */
export function ReviewsTab() {
  const online = useServer((s) => s.status === "online");
  const focus = useServer((s) => s.focus.project);
  const projects = useServer((s) => s.projects);
  const reviews = useReviews(sortedReviews);
  const loading = useReviews((s) => s.loading);
  const error = useReviews((s) => s.error);
  const [filter, setFilter] = useState<"pending" | "all">("pending");
  const pending = reviews.filter((r) => r.status === "pending").length;
  const shown = filter === "pending" ? reviews.filter((r) => r.status === "pending") : reviews;
  const name = (id: string) => (id === focus ? undefined : projects.find((p) => p.id === id)?.name ?? id);

  return (
    <div className="ag-reviews">
      <div className="ag-toolbar">
        <Segmented<"pending" | "all">
          label="Filter"
          size="sm"
          value={filter}
          onChange={setFilter}
          options={[
            { value: "pending", label: pending ? `Waiting · ${pending}` : "Waiting" },
            { value: "all", label: "All" },
          ]}
        />
        <span className="ag-toolbar__spacer" />
        {loading && <GridLoader size={10} label="Loading reviews" />}
        <IconButton icon="refresh" label="Refresh" size="sm" disabled={!online || !focus} onClick={() => void loadReviews()} />
      </div>
      {!online ? (
        <Empty size="sm" icon="review" title="Reviews need the studio server" description="Review requests from agents appear here once it is running." />
      ) : error && reviews.length === 0 ? (
        <Empty size="sm" icon="warning" title="Couldn’t load reviews" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void loadReviews() }} />
      ) : shown.length === 0 ? (
        <Empty
          size="sm"
          icon="review"
          title={filter === "pending" ? "Nothing waiting for you" : "No reviews yet"}
          description="When an agent reaches a milestone it asks you to look. Its render and question land here."
        />
      ) : (
        <div className="ag-review-list">
          {shown.map((r) => (
            <ReviewCard key={r.id} review={r} projectName={name(r.project)} />
          ))}
        </div>
      )}
    </div>
  );
}
