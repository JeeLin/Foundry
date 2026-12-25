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
    pub tag: String,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub environment: String,
}

#[derive(Clone, Debug)]
pub struct TagChoice {
    pub name: String,
    pub environments: Vec<String>,
    pub node_selector: String,
    pub defaults: String,
}

#[derive(Clone, Debug)]
pub struct NodeChoice {
    pub name: String,
    pub environment: String,
    pub online: bool,
    pub agents: Vec<String>,
    pub tags: Vec<String>,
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
    pub tags: Vec<TagChoice>,
    pub nodes: Vec<NodeChoice>,
    pub providers: Vec<ProviderChoice>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionPlan {
    pub environment: String,
    pub node: String,
    pub candidates: Vec<String>,
    pub defaults: String,
    pub can_submit: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPlan {
    pub environment: String,
    pub node: String,
    pub defaults: String,
}

pub fn normalize_tag(raw: &str) -> &str {
    raw.trim().trim_start_matches('#').trim()
}

fn node_has_agent(node: &NodeChoice, agent: &str) -> bool {
    node.agents.iter().any(|id| id == agent)
}

fn node_matches_selector(node: &NodeChoice, selector: &str) -> bool {
    selector.is_empty() || node.tags.iter().any(|tag| tag.contains(selector))
}

fn tag_names(raw: &str) -> Vec<&str> {
    raw.split([',', '，', ' ', '\t'])
        .map(normalize_tag)
        .filter(|name| !name.is_empty())
        .collect()
}

/// Intersects the environment sets of every tag; a single tag is the common
/// case, several tags narrow the landing environment to their intersection.
#[derive(Clone)]
struct TagRange {
    names: Vec<String>,
    environments: Vec<String>,
    selector: String,
    defaults: String,
}

fn tag_range(input: &SessionInput, ctx: &PlanContext) -> Result<Option<TagRange>, String> {
    let names = tag_names(&input.tag);
    if names.is_empty() {
        return Ok(None);
    }
    let mut found = Vec::new();
    for name in &names {
        let tag = ctx
            .tags
            .iter()
            .find(|tag| tag.name == *name)
            .ok_or_else(|| format!("标签 {name} 不存在"))?;
        found.push((name.to_string(), tag));
    }
    let first = found.first().map(|(_, tag)| *tag);
    let mut environments = first
        .map(|tag| tag.environments.clone())
        .unwrap_or_default();
    for (_, tag) in found.iter().skip(1) {
        environments.retain(|env| tag.environments.iter().any(|other| other == env));
        if environments.is_empty() {
            return Err(format!(
                "标签 {} 的环境交集为空，提交会被拒绝",
                names.join(" + ")
            ));
        }
    }
    if environments.is_empty() {
        return Err(format!("标签 {} 没有可选环境", names.join(" + ")));
    }
    let selector = found
        .iter()
        .filter(|(_, tag)| !tag.node_selector.is_empty())
        .map(|(_, tag)| tag.node_selector.clone())
        .collect::<Vec<_>>()
        .join(" + ");
    Ok(Some(TagRange {
        names: names.iter().map(|name| name.to_string()).collect(),
        environments,
        selector,
        defaults: first.map(|tag| tag.defaults.clone()).unwrap_or_default(),
    }))
}

fn selector_matches(node: &NodeChoice, selector: &str) -> bool {
    selector.is_empty()
        || selector
            .split(" + ")
            .all(|part| node_matches_selector(node, part))
}

fn resolve_environment(
    input: &SessionInput,
    ctx: &PlanContext,
    range: Option<TagRange>,
) -> Result<(String, Option<TagRange>), String> {
    if tag_names(&input.tag).is_empty() {
        let chosen = input.environment.trim();
        let environment = if chosen.is_empty() {
            if ctx.default_environment.is_empty() {
                if ctx.environments.len() > 1 {
                    return Err("还没有设置默认环境，请先在设置里选择默认环境".to_string());
                }
                return Err("还没有环境，请先创建环境".to_string());
            }
            ctx.default_environment.clone()
        } else {
            chosen.to_string()
        };
        if !ctx.environments.iter().any(|env| env == &environment) {
            return Err(format!("环境 {environment} 不存在"));
        }
        return Ok((environment, None));
    }
    let range = range.ok_or_else(|| "标签解析失败".to_string())?;
    let tag_names_text = range.names.join(" + ");
    let chosen = input.environment.trim();
    if !chosen.is_empty() {
        if !range.environments.iter().any(|env| env == chosen) {
            return Err(format!(
                "环境 {chosen} 不在标签 {tag_names_text} 的范围（{}）内",
                range.environments.join(" / ")
            ));
        }
        return Ok((chosen.to_string(), Some(range)));
    }
    if range.environments.len() == 1 {
        let only = range.environments.first().cloned().unwrap_or_default();
        return Ok((only, Some(range)));
    }
    // Auto landing is allowed when a tag spans environments: prefer the
    // configured default when the tag includes it, otherwise the first match.
    let picked = if range
        .environments
        .iter()
        .any(|env| env == &ctx.default_environment)
    {
        ctx.default_environment.clone()
    } else {
        range.environments.first().cloned().unwrap_or_default()
    };
    Ok((picked, Some(range)))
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

fn no_node_reason(
    environment: &str,
    tag: Option<&TagRange>,
    ctx: &PlanContext,
    agent: &str,
    selector: &str,
) -> String {
    let online_in_env: Vec<&NodeChoice> = ctx
        .nodes
        .iter()
        .filter(|node| node.environment == environment && node.online)
        .collect();
    if online_in_env.is_empty() {
        return match tag {
            Some(tag) => format!(
                "标签 {}：环境 {environment} 当前没有在线节点，提交会被拒绝",
                tag.names.join(" + ")
            ),
            None => format!("环境 {environment} 当前没有在线节点，提交会被拒绝"),
        };
    }
    let Some(tag) = tag else {
        return format!("环境 {environment} 在线节点上没有可用的 {agent}");
    };
    if !selector.is_empty()
        && !online_in_env
            .iter()
            .any(|node| selector_matches(node, selector))
    {
        return format!(
            "标签 {}：环境 {environment} 里没有满足条件 {} 的在线节点",
            tag.names.join(" + "),
            selector
        );
    }
    format!(
        "标签 {}：环境 {environment} 在线节点上没有可用的 {agent}",
        tag.names.join(" + ")
    )
}

/// Resolves a start-session request; the error string is the readable reason
/// shown to the user and returned as a 4xx message.
pub fn resolve(input: &SessionInput, ctx: &PlanContext) -> Result<ResolvedPlan, String> {
    resolve_with_range(input, ctx, tag_range(input, ctx))
}

fn resolve_with_range(
    input: &SessionInput,
    ctx: &PlanContext,
    range: Result<Option<TagRange>, String>,
) -> Result<ResolvedPlan, String> {
    let agent = input.agent.trim();
    if agent.is_empty() {
        return Err("请选择 Agent".to_string());
    }
    validate_provider_model(input, ctx)?;
    let (environment, tag) = resolve_environment(input, ctx, range?)?;
    let selector = tag.as_ref().map(|tag| tag.selector.as_str()).unwrap_or("");
    let defaults = tag
        .as_ref()
        .map(|tag| tag.defaults.clone())
        .unwrap_or_default();
    let available: Vec<&NodeChoice> = ctx
        .nodes
        .iter()
        .filter(|node| {
            node.environment == environment
                && node.online
                && node_has_agent(node, agent)
                && selector_matches(node, selector)
        })
        .collect();
    let requested = input.node.trim();
    if requested.is_empty() || requested == NODE_AUTO {
        let Some(first) = available.first() else {
            return Err(no_node_reason(
                &environment,
                tag.as_ref(),
                ctx,
                agent,
                selector,
            ));
        };
        return Ok(ResolvedPlan {
            environment,
            node: first.name.clone(),
            defaults,
        });
    }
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
    if !selector_matches(node, selector) {
        let tag_name = tag_names(&input.tag).join(" + ");
        return Err(format!(
            "节点 {requested} 不满足标签 {tag_name} 的节点条件 {selector}"
        ));
    }
    if !node_has_agent(node, agent) {
        return Err(format!("节点 {requested} 没有可用的 {agent}"));
    }
    Ok(ResolvedPlan {
        environment,
        node: requested.to_string(),
        defaults,
    })
}

fn candidate_names(environment: &str, selector: &str, ctx: &PlanContext) -> Vec<String> {
    ctx.nodes
        .iter()
        .filter(|node| {
            node.environment == environment && node.online && selector_matches(node, selector)
        })
        .map(|node| node.name.clone())
        .collect()
}

/// Preview projection: never fails, so the page can show why submit is
/// unavailable before sending.
pub fn plan(input: &SessionInput, ctx: &PlanContext) -> SessionPlan {
    let range_result = tag_range(input, ctx);
    let range = range_result.as_ref().ok().and_then(Clone::clone);
    let selector = range
        .as_ref()
        .map(|range| range.selector.clone())
        .unwrap_or_default();
    let defaults = range
        .as_ref()
        .map(|range| range.defaults.clone())
        .unwrap_or_default();
    let fallback_environment = if range_result.is_err() {
        ctx.default_environment.clone()
    } else {
        match resolve_environment(input, ctx, range) {
            Ok((environment, _)) => environment,
            Err(_) => ctx.default_environment.clone(),
        }
    };
    match resolve_with_range(input, ctx, range_result) {
        Ok(resolved) => SessionPlan {
            candidates: candidate_names(&resolved.environment, &selector, ctx),
            environment: resolved.environment,
            node: resolved.node,
            defaults: resolved.defaults,
            can_submit: true,
            reason: String::new(),
        },
        Err(reason) => SessionPlan {
            candidates: candidate_names(&fallback_environment, &selector, ctx),
            environment: fallback_environment,
            node: String::new(),
            defaults,
            can_submit: false,
            reason,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, environments: &[&str], selector: &str) -> TagChoice {
        TagChoice {
            name: name.to_string(),
            environments: environments.iter().map(|env| env.to_string()).collect(),
            node_selector: selector.to_string(),
            defaults: format!("{name} 默认做法"),
        }
    }

    fn node(
        name: &str,
        environment: &str,
        online: bool,
        agents: &[&str],
        tags: &[&str],
    ) -> NodeChoice {
        NodeChoice {
            name: name.to_string(),
            environment: environment.to_string(),
            online,
            agents: agents.iter().map(|agent| agent.to_string()).collect(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
        }
    }

    fn context() -> PlanContext {
        PlanContext {
            environments: vec!["work".to_string(), "lab".to_string()],
            default_environment: "work".to_string(),
            tags: vec![
                tag("foundry", &["work", "lab"], "gpu"),
                tag("lab-only", &["lab"], ""),
                tag("gpu", &["work"], "gpu"),
                tag("docs", &["work"], ""),
                tag("empty", &[], ""),
            ],
            nodes: vec![
                node("box", "work", true, &["opencode"], &["gpu"]),
                node("devbox", "work", true, &["opencode"], &["gpu"]),
                node("lab1", "lab", true, &["opencode"], &["gpu"]),
                node("sleepy", "work", false, &["opencode"], &["gpu"]),
            ],
            providers: vec![ProviderChoice {
                name: "openrouter".to_string(),
                default_model: "m1".to_string(),
                models: vec!["m1".to_string(), "m2".to_string()],
            }],
        }
    }

    fn input(agent: &str, tag: &str, node: &str, env: &str) -> SessionInput {
        SessionInput {
            agent: agent.to_string(),
            provider: String::new(),
            model: String::new(),
            tag: tag.to_string(),
            node: node.to_string(),
            environment: env.to_string(),
        }
    }

    #[test]
    fn without_tag_lands_in_default_environment_and_first_node() {
        let resolved = resolve(&input("opencode", "", "", ""), &context()).unwrap();
        assert_eq!(resolved.environment, "work");
        assert_eq!(resolved.node, "box");
    }

    #[test]
    fn auto_node_skips_offline_nodes() {
        let resolved = resolve(&input("opencode", "", NODE_AUTO, ""), &context()).unwrap();
        assert_eq!(resolved.node, "box");
    }

    #[test]
    fn tag_single_environment_uses_tag_defaults_and_selector() {
        let ctx = context();
        let resolved = resolve(&input("opencode", "#gpu", "", ""), &ctx).unwrap();
        assert_eq!(resolved.environment, "work");
        assert_eq!(resolved.defaults, "gpu 默认做法");
        assert_eq!(resolved.node, "box");
    }

    #[test]
    fn tag_with_multiple_environments_auto_lands_on_default() {
        let auto = resolve(&input("opencode", "foundry", "", ""), &context()).unwrap();
        assert_eq!(auto.environment, "work");
        let mut ctx = context();
        ctx.default_environment = "elsewhere".to_string();
        let fallback = resolve(&input("opencode", "foundry", "", ""), &ctx).unwrap();
        assert_eq!(fallback.environment, "work");
        let resolved = resolve(&input("opencode", "foundry", "", "lab"), &context()).unwrap();
        assert_eq!(resolved.environment, "lab");
        assert_eq!(resolved.node, "lab1");
    }

    #[test]
    fn multiple_tags_intersect_and_empty_intersection_is_rejected() {
        let ctx = context();
        let resolved = resolve(&input("opencode", "foundry,gpu", "", ""), &ctx).unwrap();
        assert_eq!(resolved.environment, "work");
        let err = resolve(&input("opencode", "gpu,lab-only", "", ""), &ctx).unwrap_err();
        assert_eq!(err, "标签 gpu + lab-only 的环境交集为空，提交会被拒绝");
        let err = resolve(&input("opencode", "no-such,docs", "", ""), &ctx).unwrap_err();
        assert_eq!(err, "标签 no-such 不存在");
    }

    #[test]
    fn missing_tag_or_environment_is_readable() {
        let ctx = context();
        assert_eq!(
            resolve(&input("opencode", "nope", "", ""), &ctx).unwrap_err(),
            "标签 nope 不存在"
        );
        assert_eq!(
            resolve(&input("opencode", "empty", "", ""), &ctx).unwrap_err(),
            "标签 empty 没有可选环境"
        );
        assert_eq!(
            resolve(&input("opencode", "lab-only", "", "work"), &ctx).unwrap_err(),
            "环境 work 不在标签 lab-only 的范围（lab）内"
        );
    }

    #[test]
    fn explicit_environment_must_exist_and_default_must_be_set() {
        let ctx = context();
        assert_eq!(
            resolve(&input("opencode", "", "", "ghost"), &ctx).unwrap_err(),
            "环境 ghost 不存在"
        );
        let mut ctx = context();
        ctx.default_environment.clear();
        assert_eq!(
            resolve(&input("opencode", "", "", ""), &ctx).unwrap_err(),
            "还没有设置默认环境，请先在设置里选择默认环境"
        );
        ctx.environments.clear();
        assert_eq!(
            resolve(&input("opencode", "", "", ""), &ctx).unwrap_err(),
            "还没有环境，请先创建环境"
        );
    }

    #[test]
    fn manual_node_must_be_in_environment_online_and_capable() {
        let ctx = context();
        assert_eq!(
            resolve(&input("opencode", "", "ghost", ""), &ctx).unwrap_err(),
            "节点 ghost 不存在"
        );
        assert_eq!(
            resolve(&input("opencode", "", "lab1", ""), &ctx).unwrap_err(),
            "手动指定的节点 lab1 不在会话环境 work 内，提交会被拒绝"
        );
        assert_eq!(
            resolve(&input("opencode", "", "sleepy", ""), &ctx).unwrap_err(),
            "节点 sleepy 当前离线"
        );
        assert_eq!(
            resolve(&input("opencode", "", "devbox", ""), &ctx)
                .unwrap()
                .node,
            "devbox"
        );
        assert_eq!(
            resolve(&input("opencode", "foundry", "devbox", "work"), &ctx)
                .unwrap()
                .node,
            "devbox"
        );
        assert_eq!(
            resolve(&input("claude", "", "devbox", ""), &ctx).unwrap_err(),
            "节点 devbox 没有可用的 claude"
        );
    }

    #[test]
    fn node_selector_must_match_for_manual_node() {
        let ctx = context();
        let mut ctx = ctx;
        ctx.tags.push(tag("workonly", &["work"], "arm64"));
        assert_eq!(
            resolve(&input("opencode", "workonly", "devbox", ""), &ctx).unwrap_err(),
            "节点 devbox 不满足标签 workonly 的节点条件 arm64"
        );
    }

    #[test]
    fn no_available_node_has_readable_reason() {
        let ctx = context();
        assert_eq!(
            resolve(&input("claude", "", "", ""), &ctx).unwrap_err(),
            "环境 work 在线节点上没有可用的 claude"
        );
        assert_eq!(
            resolve(&input("claude", "lab-only", "", ""), &ctx).unwrap_err(),
            "标签 lab-only：环境 lab 在线节点上没有可用的 claude"
        );
        let mut ctx = context();
        ctx.tags.push(tag("arm", &["work"], "arm64"));
        assert_eq!(
            resolve(&input("opencode", "arm", "", ""), &ctx).unwrap_err(),
            "标签 arm：环境 work 里没有满足条件 arm64 的在线节点"
        );
        let mut ctx = context();
        ctx.nodes.clear();
        assert_eq!(
            resolve(&input("opencode", "", "", ""), &ctx).unwrap_err(),
            "环境 work 当前没有在线节点，提交会被拒绝"
        );
        assert_eq!(
            resolve(&input("opencode", "gpu", "", ""), &ctx).unwrap_err(),
            "标签 gpu：环境 work 当前没有在线节点，提交会被拒绝"
        );
    }

    #[test]
    fn provider_and_model_are_validated() {
        let ctx = context();
        let mut request = input("opencode", "", "", "");
        request.model = "m1".to_string();
        assert_eq!(
            resolve(&request, &ctx).unwrap_err(),
            "模型 m1 需要先选择提供商"
        );
        request.provider = "ghost".to_string();
        assert_eq!(resolve(&request, &ctx).unwrap_err(), "提供商 ghost 不存在");
        request.provider = "openrouter".to_string();
        request.model = "unknown".to_string();
        assert_eq!(
            resolve(&request, &ctx).unwrap_err(),
            "模型 unknown 不在提供商 openrouter 的模型列表里"
        );
        request.model = "m2".to_string();
        assert!(resolve(&request, &ctx).is_ok());
    }

    #[test]
    fn agent_is_required() {
        assert_eq!(
            resolve(&input("", "", "", ""), &context()).unwrap_err(),
            "请选择 Agent"
        );
    }

    #[test]
    fn plan_preview_lists_candidates_and_reasons() {
        let ctx = context();
        let ready = plan(&input("opencode", "gpu", NODE_AUTO, ""), &ctx);
        assert!(ready.can_submit);
        assert_eq!(ready.environment, "work");
        assert_eq!(ready.node, "box");
        assert_eq!(ready.candidates, vec!["box", "devbox"]);
        assert_eq!(ready.defaults, "gpu 默认做法");

        let blocked = plan(&input("opencode", "gpu,lab-only", "", ""), &ctx);
        assert!(!blocked.can_submit);
        assert_eq!(
            blocked.reason,
            "标签 gpu + lab-only 的环境交集为空，提交会被拒绝"
        );
        assert_eq!(blocked.environment, "work");

        let rejected_environment = plan(&input("opencode", "gpu", "", "lab"), &ctx);
        assert!(!rejected_environment.can_submit);
        assert_eq!(
            rejected_environment.reason,
            "环境 lab 不在标签 gpu 的范围（work）内"
        );
        assert_eq!(rejected_environment.environment, "work");

        let multiple = plan(&input("opencode", "foundry", "", ""), &ctx);
        assert!(multiple.can_submit);
        assert_eq!(multiple.environment, "work");
        assert_eq!(multiple.candidates, vec!["box", "devbox"]);
    }
}
