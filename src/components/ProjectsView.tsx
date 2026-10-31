import React from "react";
import { Edit3, FolderOpen, Plus, Terminal, Trash2 } from "lucide-react";
import type { LocalShell, ProjectRecord } from "../types/models";

interface ProjectsViewProps {
  projects: ProjectRecord[];
  onOpenProject: (project: ProjectRecord) => void;
  onNewProject: () => void;
  onEditProject: (project: ProjectRecord) => void;
  onDeleteProject: (id: string) => Promise<void>;
}

export const SHELL_LABELS: Record<LocalShell, string> = {
  powershell: "PowerShell",
  cmd: "CMD",
  wsl: "WSL",
  system: "Terminal",
};

export const ProjectsView: React.FC<ProjectsViewProps> = ({
  projects,
  onOpenProject,
  onNewProject,
  onEditProject,
  onDeleteProject,
}) => {
  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
      <div className="px-6 py-4 border-b border-line bg-canvas flex items-center justify-between">
        <div>
          <h1 className="text-base font-semibold text-fg flex items-center gap-2">
            <FolderOpen className="w-4 h-4 text-accent-soft" />
            Projects
          </h1>
          <p className="text-xs text-muted mt-0.5">
            One click opens a local terminal already inside the project folder.
          </p>
        </div>

        <button
          onClick={onNewProject}
          className="px-3.5 py-2 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
        >
          <Plus className="w-3.5 h-3.5" />
          New Project
        </button>
      </div>

      <div className="flex-1 overflow-y-auto px-5 py-4">
        {projects.length === 0 ? (
          <div className="rounded-xl bg-surface/70 border border-line p-6 flex flex-col items-center justify-center text-center max-w-lg mx-auto my-4">
            <div className="w-11 h-11 rounded-xl bg-accent/15 border border-accent/30 flex items-center justify-center mb-2.5">
              <FolderOpen className="w-5 h-5 text-accent-soft" />
            </div>
            <h3 className="text-sm font-semibold text-fg">
              Add your first project
            </h3>
            <p className="text-xs text-muted mt-1 mb-3.5">
              Open a local terminal, <code>cd</code> into your project, then use
              the <span className="text-soft">⋯</span> menu on its tab and pick{" "}
              <span className="text-soft">Add to Project</span>. Or add one here.
            </p>
            <button
              onClick={onNewProject}
              className="px-4 py-2 rounded-lg bg-raised-2 text-fg text-xs font-medium flex items-center gap-1.5 border border-line-strong transition cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" />
              New project
            </button>
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3">
            {projects.map((project) => (
              <div
                key={project.id}
                onClick={() => onOpenProject(project)}
                title={`Open ${SHELL_LABELS[project.shell]} in ${project.path}`}
                className="group rounded-xl bg-surface hover:bg-raised border border-line hover:border-line-strong px-3.5 py-3 flex items-center justify-between gap-3 transition cursor-pointer select-none shadow-xs"
              >
                <div className="flex items-center gap-3 min-w-0">
                  <div className="w-10 h-10 rounded-xl bg-accent/15 border border-accent/30 flex items-center justify-center shrink-0">
                    <Terminal className="w-4.5 h-4.5 text-accent-soft" />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[13px] font-semibold text-fg truncate leading-snug">
                      {project.name}
                    </div>
                    <div className="text-[11px] text-muted truncate mt-0.5">
                      {SHELL_LABELS[project.shell]} ·{" "}
                      <span className="font-mono">{project.path}</span>
                    </div>
                  </div>
                </div>

                {/* Hover quick actions, same pattern as Hosts */}
                <div
                  onClick={(e) => e.stopPropagation()}
                  className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity shrink-0"
                >
                  <button
                    onClick={() => onOpenProject(project)}
                    className="p-1.5 rounded-lg bg-raised-2 hover:bg-ok-strong text-fg hover:text-white transition cursor-pointer"
                    title="Open terminal here"
                  >
                    <Terminal className="w-3.5 h-3.5" />
                  </button>
                  <button
                    onClick={() => onEditProject(project)}
                    className="p-1.5 rounded-lg hover:bg-raised-2 text-muted hover:text-fg transition cursor-pointer"
                    title="Edit Project"
                  >
                    <Edit3 className="w-3.5 h-3.5" />
                  </button>
                  <button
                    onClick={() => onDeleteProject(project.id)}
                    className="p-1.5 rounded-lg hover:bg-danger/20 text-muted hover:text-danger-soft transition cursor-pointer"
                    title="Delete Project"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
