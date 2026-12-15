<template>
<div class="terminal">
<div class="bar"><span></span><span></span><span></span></div>
<pre><span class="p">❯</span> devctl up
<span class="ok">✓</span> pod        <span class="d">feat-a.api.acme.local</span>
<span class="ok">✓</span> postgres   <span class="d">postgres.feat-a.api.acme.local:5432</span>   <span class="c">worktree</span>
<span class="ok">✓</span> floci      <span class="d">floci.api.acme.local:4566</span>            <span class="c">shared by the project</span>

<span class="p">❯</span> devctl exec -d --name web -- npm run dev
<span class="ok">✓</span> web        <span class="d">feat-a.api.acme.local:3000</span>

<span class="p">❯</span> devctl ports 3000
:3000  main.api.acme.local      npm run dev   <span class="c">acme/api · main   · you</span>
:3000  feat-a.api.acme.local    npm run dev   <span class="c">acme/api · feat-a · claude:1a2b3c4d</span>

<span class="p">❯</span> devctl ls --orphans
<span class="warn">leftover</span>  vite :5173   <span class="c">acme/web · fix-nav · session ended 2h ago</span>
</pre>
</div>
</template>
