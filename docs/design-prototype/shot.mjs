import { fileURLToPath } from 'node:url';

const pwModule = process.env.PLAYWRIGHT_INDEX || 'playwright';
const { chromium } = await import(pwModule);
const here = fileURLToPath(new URL('.', import.meta.url));
const base = new URL('./index.html', import.meta.url).href;
const out = `${here}shots`;
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const errors = [];
page.on('pageerror', e => errors.push('pageerror: ' + e.message));
page.on('console', m => { if (m.type() === 'error') errors.push('console: ' + m.text()); });

await page.goto(base + '#/home');
await page.waitForTimeout(400);
await page.screenshot({ path: out + '/01-home.png' });

// 首页交互：/项目名 解析成功
await page.fill('#fd-home-prompt', '/foundry-core 跑覆盖率门禁');
await page.click('#home-composer button[type=submit]');
await page.waitForTimeout(200);
const opened = await page.textContent('#home-opened').catch(() => '(无)');
console.log('slash-ok text:', opened);

// 首页交互：未知项目报错直给
await page.fill('#fd-home-prompt', '/nosuchproject 写点东西');
await page.click('#home-composer button[type=submit]');
await page.waitForTimeout(200);
const errText = await page.textContent('#home-draft-error').catch(() => '(无)');
const errVisible = await page.isVisible('#home-draft-error').catch(() => false);
console.log('slash-bad visible:', errVisible, 'text:', errText);

// 项目页 hash 路由
await page.goto(base + '#/project');
await page.waitForTimeout(400);
await page.screenshot({ path: out + '/02-project.png' });

// 打开任务详情抽屉（失败任务 t5）
await page.click('[data-open-task="t5"]');
await page.waitForTimeout(300);
await page.screenshot({ path: out + '/03-project-drawer.png' });
const drawerTitle = await page.textContent('#drawer-title');
const drawerFail = await page.textContent('#drawer-failure');
console.log('drawer:', drawerTitle, '|', drawerFail);
// Esc 关闭
await page.keyboard.press('Escape');
await page.waitForTimeout(200);
console.log('drawer hidden after Esc:', await page.isHidden('#task-drawer'));

// 设置页
await page.goto(base + '#/settings');
await page.waitForTimeout(400);
await page.screenshot({ path: out + '/04-settings.png' });

// 资源抽屉（新增资源，provider 表单）——当前在设置「设备」分区，先切到资源库分区
await page.click('[data-settings-tab="library"]');
await page.waitForTimeout(200);
await page.screenshot({ path: out + '/04b-settings-library.png' });
await page.waitForTimeout(300);
await page.screenshot({ path: out + '/05-settings-resource-drawer.png' });
console.log('resource drawer visible:', await page.isVisible('#resource-drawer'));
await page.keyboard.press('Escape');

// g 序列切页：g 然后 p
await page.evaluate(() => { document.body.focus(); });
await page.keyboard.press('g');
await page.keyboard.press('p');
await page.waitForTimeout(300);
console.log('after g+p hash:', await page.evaluate(() => location.hash));

// 三主题：读 :root[data-theme=eye] 计算样式 accent（整页重载，避免同文档 hash 不触发 hashchange）
await page.goto(base + '#/home', { waitUntil: 'load' }).catch(() => {});
await page.waitForTimeout(400);
await page.evaluate(() => document.documentElement.dataset.theme = 'eye');
await page.waitForTimeout(200);
const eyeAccent = await page.evaluate(() => getComputedStyle(document.querySelector('.fd-button--primary')).backgroundColor);
console.log('eye primary bg:', eyeAccent);
await page.screenshot({ path: out + '/06-home-eye.png' });

console.log('JS errors:', errors.length ? errors : 'none');
await browser.close();
