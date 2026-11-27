import { Icon } from "../icons";
import { openSheet } from "../lib/store";
import { Empty } from "../ui";
import { presetCreateTemplate, TEMPLATES } from "./CreateProject";

/** Shown instead of project areas when the workspace has no projects yet. */
export function Onboarding() {
  return (
    <div className="onboard">
      <Empty
        fill={false}
        title="Start your first project"
        description="Paint, draw and animate with agents at your side. Pick a starting point; you can change everything later."
        action={{ label: "New project", icon: "plus", variant: "accent", kbd: "mod+shift+n", onClick: () => openSheet("create-project") }}
      />
      <div className="onboard__templates" role="group" aria-label="Start from a template">
        {TEMPLATES.map((t) => (
          <button
            key={t.id}
            type="button"
            className="template-card"
            aria-label={`New ${t.name} project: ${t.desc}`}
            onClick={() => {
              presetCreateTemplate(t.id);
              openSheet("create-project");
            }}
          >
            <span className="template-card__thumb">
              <Icon name={t.icon} size={18} />
            </span>
            <span className="template-card__name">{t.name}</span>
            <span className="template-card__desc">{t.desc}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
