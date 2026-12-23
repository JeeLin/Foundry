# 缺陷池

| 提出版本 | 优先级 | 标题 | 来源 | 描述 |
|----------|--------|------|------|------|
| v0.1.8 | 🟡 | 新建 Agent 会话只收名称而不是用户要对 Agent 说的话 | 用户反馈 | `packages/web/src/components/AppDialogs.vue` 的 session 表单只有「名称」输入（`data-test="form-name"`），agent 选择在 `data-test="form-agent"`；`packages/web/src/api.ts` 的 `createSession` POST `/api/sessions` 只传 `{ title, node_name, agent }`：用户想输入的初始消息无处可填，Agent 也无从根据消息命名；节点端 `apps/node/src/main.rs` 的 `start_session`只做 `session/new`，没有 `session/prompt` 下发通道，工作区也没有回复展示。断言：新建会话表单应接受用户要对 Agent 说的话，并把该消息作为初始 prompt 交给 Agent；会话标题由消息派生（或由 Agent 回报）。用户裁定：本版本只记录，下个里程碑单独做对话通道。 |
