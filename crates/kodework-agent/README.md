# kodework-agent

`kodework-agent` 是可选的远程后台执行组件。它只监听 loopback，建议通过 SSH 本地端口转发访问，不应直接暴露到公网。

## 启动

令牌必须至少 32 个字符，且不能包含空白、控制字符或换行以外的内容。推荐使用权限为仅运行用户可读的令牌文件：

```text
kodework-agent.exe --port 43127 --token-file C:\Users\user\.config\kodework\agent.token
```

也可使用环境变量 `KODEWORK_AGENT_TOKEN`。命令行不接受 token 参数，避免令牌出现在进程列表、崩溃报告或 shell 历史中。

## 协议与边界

- 每个 TCP 连接只处理一个 JSON 请求。
- 首行是 token，第二行是请求；协议读取与写入均有 10 秒超时。
- 单行请求最大 1 MiB，stdout、stderr 分别最多保留 256 KiB；执行超时限制为 1–3600 秒。查询操作最多 10 秒。
- 同时最多 32 个连接；超出连接直接关闭。
- 支持 `status`、`exec`、`tmux_sessions`、`slurm_jobs` 请求。
- agent 不负责 SSH 身份认证、Tailscale 登录或公网访问控制；这些由 Kodework 主程序和 SSH 隧道负责。


## 版本与只读 HPC 查询

旧版请求仍可省略版本号。新客户端可发送 `{"protocol_version":1,"cmd":"status"}`，读取响应的 `protocol_version` 和 `supported_requests`。不支持的协议版本在执行命令前拒绝。

`{"protocol_version":1,"cmd":"slurm_jobs"}` 仅调用固定参数的 `squeue --me --local --noheader --format=%i|%T|%M`（作业 ID、状态和运行时长）。它不接收任意参数，不提交、取消或改变作业，不绕过调度器权限。返回文本保留在有界 stdout 中；缺少 squeue、超时、非零退出或截断均不是成功的完整作业列表。需要远端站点有适用的 Slurm 版本与配置；[官方 squeue 文档](https://slurm.schedmd.com/squeue.html)。

`supported_requests` 表示协议认识的请求，而不是已探测到远端安装了 Slurm 或 tmux。此接口是可选 Agent 的协议原型，并非已发布的桌面 HPC UI 或真实集群验收。请遵守站点政策，避免高频轮询调度器。

子进程不继承 `KODEWORK_AGENT_TOKEN`。超时和 drop 会尝试终止直接子进程，不承诺清理任意派生进程树；持久化作业仍应由远程调度器或会话系统管理。
