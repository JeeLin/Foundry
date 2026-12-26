//! Pure session-start planning: resolves the landing environment, candidate
//! nodes, defaults and readable rejection reasons. Both the preview endpoint
//! and session creation call this so the rules live in one place.

use serde::{Deserialize, Serialize};

pub const NODE_AUTO: &str = "自动";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SessionInput {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub environment: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectChoice {
    pub id: String,
    pub name: String,
    pub environments: Vec<String>,
    pub defaults_text: String,
    pub git_repo: String,
    pub base_branch: String,
}

#[derive(Clone, Debug)]
pub struct NodeChoice {
    pub name: String,
    pub environment: String,
    pub online: bool,
    pub agents: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ProviderChoice {
    pub name: String,
    pub default_model: String,
    pub models: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct PlanContext {
    pub environments: Vec<String>,
    pub default_environment: String,
    pub projects: Vec<ProjectChoice>,
    pub nodes: Vec<NodeChoice>,
    pub providers: Vec<ProviderChoice>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionPlan {
    pub environment: String,
    pub node: String,
    pub candidates: Vec<String>,
    pub defaults: String,
    pub project_id: String,
    pub project_name: String,
    pub git_repo: String,
    pub base_branch: String,
    pub branch_prefix: String,
    pub can_submit: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPlan {
    pub environment: String,
    pub node: String,
    pub defaults: String,
    pub project_id: String,
    pub project_name: String,
    pub git_repo: String,
    pub base_branch: String,
    pub branch_prefix: String,
}

fn node_has_agent(node: &NodeChoice, agent: &str) -> bool {
    node.agents.iter().any(|id| id == agent)
}

pub fn project_slug(name: &str) -> String {
    let slug: String = name
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

fn find_project<'a>(
    input: &SessionInput,
    ctx: &'a PlanContext,
) -> Result<Option<&'a ProjectChoice>, String> {
    let id = input.project_id.trim();
    if id.is_empty() {
        return Ok(None);
    }
    let project = ctx
        .projects
        .iter()
        .find(|project| project.id == id)
        .ok_or_else(|| format!("项目 {id} 不存在"))?;
    if project.environments.is_empty() {
        return Err(format!("项目 {} 还没有绑定环境", project.name));
    }
    Ok(Some(project))
}

fn resolve_environment(
    input: &SessionInput,
    ctx: &PlanContext,
    project: Option<&ProjectChoice>,
) -> Result<String, String> {
    let chosen = input.environment.trim();
    let Some(project) = project else {
        if !chosen.is_empty() {
            if !ctx.environments.iter().any(|env| env == chosen) {
                return Err(format!("环境 {chosen} 不存在"));
            }
            return Ok(chosen.to_string());
        }
        if ctx.default_environment.is_empty() {
            if ctx.environments.len() > 1 {
                return Err("还没有设置默认环境，请先在设置里选择默认环境".to_string());
            }
            return Err("还没有环境，请先创建环境".to_string());
        }
        if !ctx
            .environments
            .iter()
            .any(|env| env == &ctx.default_environment)
        {
            return Err(format!("默认环境 {} 不存在", ctx.default_environment));
        }
        return Ok(ctx.default_environment.clone());
    };
    if !chosen.is_empty() {
        if !project.environments.iter().any(|env| env == chosen) {
            return Err(format!(
                "环境 {chosen} 不在项目 {} 的环境范围（{}）内",
                project.name,
                project.environments.join(" / ")
            ));
        }
        return Ok(chosen.to_string());
    }
    let first = project.environments.first().cloned().unwrap_or_default();
    if project.environments.len() == 1 {
        return Ok(first.clone());
    }
    if project
        .environments
        .iter()
        .any(|env| env == &ctx.default_environment)
    {
        return Ok(ctx.default_environment.clone());
    }
    Ok(first.clone())
}

fn validate_provider_model(input: &SessionInput, ctx: &PlanContext) -> Result<(), String> {
    let provider_name = input.provider.trim();
    let model = input.model.trim();
    if provider_name.is_empty() {
        if !model.is_empty() {
            return Err(format!("模型 {model} 需要先选择提供商"));
        }
        return Ok(());
    }
    let provider = ctx
        .providers
        .iter()
        .find(|provider| provider.name == provider_name)
        .ok_or_else(|| format!("提供商 {provider_name} 不存在"))?;
    if !model.is_empty()
        && model != provider.default_model
        && !provider.models.iter().any(|known| known == model)
    {
        return Err(format!(
            "模型 {model} 不在提供商 {provider_name} 的模型列表里"
        ));
    }
    Ok(())
}

fn no_node_reason(environment: &str, ctx: &PlanContext, agent: &str) -> String {
    let online_in_env: Vec<&NodeChoice> = ctx
        .nodes
        .iter()
        .filter(|node| node.environment == environment && node.online)
        .collect();
    if online_in_env.is_empty() {
        return format!("环境 {environment} 当前没有在线节点，提交会被拒绝");
    }
    format!("环境 {environment} 在线节点上没有可用的 {agent}")
}

/// Resolves a start-session request; the error string is the readable reason
/// shown to the user and returned as a 4xx message.
pub fn resolve(input: &SessionInput, ctx: &PlanContext) -> Result<ResolvedPlan, String> {
    let agent = input.agent.trim();
    if agent.is_empty() {
        return Err("请选择 Agent".to_string());
    }
    validate_provider_model(input, ctx)?;
    let project = find_project(input, ctx)?;
    let environment = resolve_environment(input, ctx, project)?;
    let available: Vec<&NodeChoice> = ctx
        .nodes
        .iter()
        .filter(|node| {
            node.environment == environment && node.online && node_has_agent(node, agent)
        })
        .collect();
    let requested = input.node.trim();
    let node = if requested.is_empty() || requested == NODE_AUTO {
        available
            .first()
            .map(|node| node.name.clone())
            .ok_or_else(|| no_node_reason(&environment, ctx, agent))?
    } else {
        let Some(node) = ctx.nodes.iter().find(|node| node.name == requested) else {
            return Err(format!("节点 {requested} 不存在"));
        };
        if node.environment != environment {
            return Err(format!(
                "手动指定的节点 {requested} 不在会话环境 {environment} 内，提交会被拒绝"
            ));
        }
        if !node.online {
            return Err(format!("节点 {requested} 当前离线"));
        }
        if !node_has_agent(node, agent) {
            return Err(format!("节点 {requested} 没有可用的 {agent}"));
        }
        requested.to_string()
    };
    let (project_id, project_name, git_repo, base_branch, branch_prefix, defaults) = match project {
        Some(project) => (
            project.id.clone(),
            project.name.clone(),
            project.git_repo.clone(),
            project.base_branch.clone(),
            if project.git_repo.is_empty() {
                String::new()
            } else {
                format!("fd/{}/", project_slug(&project.name))
            },
            project.defaults_text.clone(),
        ),
        None => (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    Ok(ResolvedPlan {
        environment,
        node,
        defaults,
        project_id,
        project_name,
        git_repo,
        base_branch,
        branch_prefix,
    })
}

fn candidate_names(environment: &str, ctx: &PlanContext) -> Vec<String> {
    ctx.nodes
        .iter()
        .filter(|node| node.environment == environment && node.online)
        .map(|node| node.name.clone())
        .collect()
}

/// Preview projection: never fails, so the page can show why submit is
/// unavailable before sending.
pub fn plan(input: &SessionInput, ctx: &PlanContext) -> SessionPlan {
    let project = find_project(input, ctx).ok().flatten();
    let fallback_environment = resolve_environment(input, ctx, project)
        .or_else(|_| resolve_environment(input, ctx, None))
        .unwrap_or_else(|_| ctx.default_environment.clone());
    match resolve(input, ctx) {
        Ok(resolved) => SessionPlan {
            candidates: candidate_names(&resolved.environment, ctx),
            environment: resolved.environment,
            node: resolved.node,
            defaults: resolved.defaults,
            project_id: resolved.project_id,
            project_name: resolved.project_name,
            git_repo: resolved.git_repo,
            base_branch: resolved.base_branch,
            branch_prefix: resolved.branch_prefix,
            can_submit: true,
            reason: String::new(),
        },
        Err(reason) => SessionPlan {
            candidates: candidate_names(&fallback_environment, ctx),
            environment: fallback_environment,
            node: String::new(),
            defaults: project
                .map(|project| project.defaults_text.clone())
                .unwrap_or_default(),
            project_id: project
                .map(|project| project.id.clone())
                .unwrap_or_default(),
            project_name: project
                .map(|project| project.name.clone())
                .unwrap_or_default(),
            git_repo: project
                .map(|project| project.git_repo.clone())
                .unwrap_or_default(),
            base_branch: project
                .map(|project| project.base_branch.clone())
                .unwrap_or_default(),
            branch_prefix: project
                .filter(|project| !project.git_repo.is_empty())
                .map(|project| format!("fd/{}/", project_slug(&project.name)))
                .unwrap_or_default(),
            can_submit: false,
            reason,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, name: &str, envs: &[&str], repo: &str) -> ProjectChoice {
        ProjectChoice {
            id: id.to_string(),
            name: name.to_string(),
            environments: envs.iter().map(|env| env.to_string()).collect(),
            defaults_text: format!("{name} 默认做法"),
            git_repo: repo.to_string(),
            base_branch: "main".to_string(),
        }
    }

    fn node(name: &str, environment: &str, online: bool, agents: &[&str]) -> NodeChoice {
        NodeChoice {
            name: name.to_string(),
            environment: environment.to_string(),
            online,
            agents: agents.iter().map(|agent| agent.to_string()).collect(),
        }
    }

    fn context() -> PlanContext {
        PlanContext {
            environments: vec!["work".to_string(), "lab".to_string()],
            default_environment: "work".to_string(),
            projects: vec![
                project("p1", "Foundry", &["work", "lab"], "acme/foundry"),
                project("p2", "Docs", &["lab"], ""),
                project("p3", "Broken", &[], ""),
            ],
            nodes: vec![
                node("box", "work", true, &["opencode"]),
                node("devbox", "work", true, &["opencode"]),
                node("noagent", "work", true, &["goose"]),
                node("lab1", "lab", true, &["opencode"]),
                node("sleepy", "work", false, &["opencode"]),
            ],
            providers: vec![ProviderChoice {
                name: "openrouter".to_string(),
                default_model: "m1".to_string(),
                models: vec!["m1".to_string(), "m2".to_string()],
            }],
        }
    }

    fn input(agent: &str, project: &str, node: &str, env: &str) -> SessionInput {
        SessionInput {
            agent: agent.to_string(),
            provider: String::new(),
            model: String::new(),
            project_id: project.to_string(),
            node: node.to_string(),
            environment: env.to_string(),
        }
    }

    #[test]
    fn without_project_lands_in_default_environment_and_first_node() {
        let resolved = resolve(&input("opencode", "", "", ""), &context()).unwrap();
        assert_eq!(resolved.environment, "work");
        assert_eq!(resolved.node, "box");
        assert_eq!(resolved.project_id, "");
        assert_eq!(resolved.branch_prefix, "");
    }

    #[test]
    fn auto_node_skips_offline_nodes() {
        let resolved = resolve(&input("opencode", "", NODE_AUTO, ""), &context()).unwrap();
        assert_eq!(resolved.node, "box");
    }

    #[test]
    fn project_filters_environments_and_prefills_git_defaults() {
        let resolved = resolve(&input("opencode", "p1", "", ""), &context()).unwrap();
        assert_eq!(resolved.environment, "work");
        assert_eq!(resolved.project_id, "p1");
        assert_eq!(resolved.project_name, "Foundry");
        assert_eq!(resolved.git_repo, "acme/foundry");
        assert_eq!(resolved.branch_prefix, "fd/foundry/");
        assert_eq!(resolved.defaults, "Foundry 默认做法");
    }

    #[test]
    fn single_environment_project_picks_that_environment() {
        let resolved = resolve(&input("opencode", "p2", "", ""), &context()).unwrap();
        assert_eq!(resolved.environment, "lab");
        assert_eq!(resolved.branch_prefix, "");
    }

    #[test]
    fn project_without_default_environment_uses_first_environment() {
        let mut ctx = context();
        ctx.default_environment = "nowhere".to_string();
        let resolved = resolve(&input("opencode", "p1", "", ""), &ctx).unwrap();
        assert_eq!(resolved.environment, "work");
    }

    #[test]
    fn explicit_environment_inside_the_project_is_used() {
        let resolved = resolve(&input("opencode", "p1", "", "lab"), &context()).unwrap();
        assert_eq!(resolved.environment, "lab");
        assert_eq!(resolved.node, "lab1");
    }

    #[test]
    fn plan_falls_back_to_default_environment_when_both_resolutions_fail() {
        let failed = plan(&input("opencode", "p1", "", "ghost"), &context());
        assert!(!failed.can_submit);
        assert_eq!(failed.environment, "work");
        assert_eq!(failed.project_id, "p1");
    }

    #[test]
    fn plan_keeps_branch_prefix_when_a_git_project_fails_resolution() {
        let mut ctx = context();
        ctx.nodes.clear();
        let failed = plan(&input("opencode", "p1", "", ""), &ctx);
        assert!(!failed.can_submit);
        assert_eq!(failed.branch_prefix, "fd/foundry/");
    }

    #[test]
    fn explicit_environment_must_belong_to_project() {
        let error = resolve(&input("opencode", "p2", "", "work"), &context()).unwrap_err();
        assert!(error.contains("不在项目 Docs 的环境范围"));
    }

    #[test]
    fn explicit_environment_must_exist_without_project() {
        let error = resolve(&input("opencode", "", "", "ghost"), &context()).unwrap_err();
        assert_eq!(error, "环境 ghost 不存在");
    }

    #[test]
    fn missing_default_environment_is_reported() {
        let mut ctx = context();
        ctx.default_environment = String::new();
        let error = resolve(&input("opencode", "", "", ""), &ctx).unwrap_err();
        assert_eq!(error, "还没有设置默认环境，请先在设置里选择默认环境");
    }

    #[test]
    fn no_environments_is_reported() {
        let mut ctx = context();
        ctx.environments.clear();
        ctx.default_environment.clear();
        let error = resolve(&input("opencode", "", "", ""), &ctx).unwrap_err();
        assert_eq!(error, "还没有环境，请先创建环境");
    }

    #[test]
    fn unavailable_default_environment_is_reported() {
        let mut ctx = context();
        ctx.default_environment = "ghost".to_string();
        let error = resolve(&input("opencode", "", "", ""), &ctx).unwrap_err();
        assert_eq!(error, "默认环境 ghost 不存在");
    }

    #[test]
    fn unknown_project_is_reported() {
        let error = resolve(&input("opencode", "nope", "", ""), &context()).unwrap_err();
        assert_eq!(error, "项目 nope 不存在");
    }

    #[test]
    fn project_without_environments_is_reported() {
        let error = resolve(&input("opencode", "p3", "", ""), &context()).unwrap_err();
        assert_eq!(error, "项目 Broken 还没有绑定环境");
    }

    #[test]
    fn manual_node_must_exist_in_environment_be_online_and_have_agent() {
        assert_eq!(
            resolve(&input("opencode", "", "ghost", ""), &context()).unwrap_err(),
            "节点 ghost 不存在"
        );
        assert_eq!(
            resolve(&input("opencode", "", "lab1", ""), &context()).unwrap_err(),
            "手动指定的节点 lab1 不在会话环境 work 内，提交会被拒绝"
        );
        assert_eq!(
            resolve(&input("opencode", "", "sleepy", ""), &context()).unwrap_err(),
            "节点 sleepy 当前离线"
        );
        assert_eq!(
            resolve(&input("opencode", "", "noagent", ""), &context()).unwrap_err(),
            "节点 noagent 没有可用的 opencode"
        );
        let resolved = resolve(&input("opencode", "", "devbox", ""), &context()).unwrap();
        assert_eq!(resolved.node, "devbox");
    }

    #[test]
    fn missing_agent_and_provider_problem_are_reported() {
        assert_eq!(
            resolve(&input("", "", "", ""), &context()).unwrap_err(),
            "请选择 Agent"
        );
        let mut with_model = input("opencode", "", "", "");
        with_model.model = "m1".to_string();
        assert_eq!(
            resolve(&with_model, &context()).unwrap_err(),
            "模型 m1 需要先选择提供商"
        );
        let mut with_provider = input("opencode", "", "", "");
        with_provider.provider = "ghost".to_string();
        assert_eq!(
            resolve(&with_provider, &context()).unwrap_err(),
            "提供商 ghost 不存在"
        );
        let mut with_unknown_model = input("opencode", "", "", "");
        with_unknown_model.provider = "openrouter".to_string();
        with_unknown_model.model = "m9".to_string();
        assert_eq!(
            resolve(&with_unknown_model, &context()).unwrap_err(),
            "模型 m9 不在提供商 openrouter 的模型列表里"
        );
        let mut with_known_model = input("opencode", "", "", "");
        with_known_model.provider = "openrouter".to_string();
        with_known_model.model = "m2".to_string();
        assert!(resolve(&with_known_model, &context()).is_ok());
    }

    #[test]
    fn no_online_node_reason_mentions_environment_or_agent() {
        let mut ctx = context();
        ctx.nodes.retain(|node| node.name == "sleepy");
        let error = resolve(&input("opencode", "", "", ""), &ctx).unwrap_err();
        assert_eq!(error, "环境 work 当前没有在线节点，提交会被拒绝");
        let error = resolve(&input("missing", "", "", ""), &ctx).unwrap_err();
        assert!(error.contains("当前没有在线节点"));
        let error = resolve(&input("missing", "", "", ""), &context()).unwrap_err();
        assert_eq!(error, "环境 work 在线节点上没有可用的 missing");
    }

    #[test]
    fn plan_reports_candidates_and_reason_without_failing() {
        let planned = plan(&input("opencode", "p1", "", ""), &context());
        assert!(planned.can_submit);
        assert_eq!(planned.candidates, vec!["box", "devbox", "noagent"]);
        assert_eq!(planned.project_id, "p1");
        assert_eq!(planned.branch_prefix, "fd/foundry/");
        assert_eq!(planned.reason, "");

        let failed = plan(&input("opencode", "nope", "", ""), &context());
        assert!(!failed.can_submit);
        assert_eq!(failed.project_id, "");
        assert_eq!(failed.environment, "work");
        assert!(failed.reason.contains("项目 nope 不存在"));
    }

    #[test]
    fn plan_keeps_project_details_when_other_checks_fail() {
        let mut ctx = context();
        ctx.nodes.clear();
        let failed = plan(&input("opencode", "p2", "", ""), &ctx);
        assert!(!failed.can_submit);
        assert_eq!(failed.project_id, "p2");
        assert_eq!(failed.git_repo, "");
        assert_eq!(failed.branch_prefix, "");
        assert_eq!(failed.environment, "lab");
    }

    #[test]
    fn project_slug_falls_back_when_name_has_no_ascii_alnum() {
        assert_eq!(project_slug("  !!! "), "project");
        assert_eq!(project_slug("Foundry App!"), "foundry-app");
    }
}
