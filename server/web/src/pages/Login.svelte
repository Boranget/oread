<script>
  import { createEventDispatcher } from 'svelte';
  import { api, setSession, parseJwt } from '../lib/api.js';

  const dispatch = createEventDispatcher();
  let username = '';
  let password = '';
  let error = '';

  async function submit() {
    error = '';
    if (!username || !password) {
      error = '请输入用户名和密码';
      return;
    }
    try {
      const { token } = await api.login(username, password);
      const claims = parseJwt(token);
      setSession(token, claims.role || 'user');
      dispatch('loggedin', claims.role || 'user');
    } catch (e) {
      error = '登录失败：' + e.message;
    }
  }
</script>

<div class="container">
  <div class="card" style="max-width:380px;margin:8vh auto 0">
    <h2>登录 Boranlib</h2>
    <p class="muted">家庭图书馆：请使用管理员为你开通的账号登录。</p>
    <input placeholder="用户名" bind:value={username} />
    <div style="height:8px"></div>
    <input
      type="password"
      placeholder="密码"
      bind:value={password}
      on:keydown={(e) => e.key === 'Enter' && submit()}
    />
    <div style="height:12px"></div>
    <button style="width:100%" on:click={submit}>登录</button>
    {#if error}<p class="err">{error}</p>{/if}
    <div style="height:12px"></div>
    <p class="muted" style="text-align:center">还没有账号？请联系管理员开通。</p>
  </div>
</div>
