'use strict';
'require view';
'require rpc';
'require poll';

var callStatus = rpc.declare({
	object: 'luci.node-quality',
	method: 'status'
});

var callOrders = rpc.declare({
	object: 'luci.node-quality',
	method: 'orders'
});

var callTrigger = rpc.declare({
	object: 'luci.node-quality',
	method: 'trigger',
	params: [ 'force_refresh', 'no_reload', 'force_reload', 'profile', 'all_profiles' ]
});

var callLog = rpc.declare({
	object: 'luci.node-quality',
	method: 'log',
	params: [ 'lines' ]
});

var callGetConfig = rpc.declare({
	object: 'luci.node-quality',
	method: 'get_config'
});

var callSetConfig = rpc.declare({
	object: 'luci.node-quality',
	method: 'set_config',
	params: [
		'enabled', 'cron_enabled', 'cron_hour', 'cron_minute',
		'cache_ttl_hours', 'cache_prune_days', 'max_cache_entries',
		'delay_penalty_ms', 'region_strategy', 'ai_strategy', 'region_delay_gap_ms', 'region_delay_ratio_pct',
		'speedtest_enabled', 'speedtest_url', 'speedtest_top_k', 'speedtest_threads',
		'speedtest_max_secs', 'speedtest_max_mb', 'speedtest_manual_threads', 'speedtest_manual_secs', 'speedtest_manual_mb',
		'speed_cache_ttl_hours', 'weight_purity', 'weight_delay', 'weight_speed',
		'sticky_score_margin', 'speed_min_mbps',
		'concurrency', 'min_valid_percent', 'auto_reload',
		'cron_all_profiles', 'update_repo', 'response_target'
	]
});

var callSpeedtest = rpc.declare({
	object: 'luci.node-quality',
	method: 'speedtest',
	params: [ 'group', 'node', 'secs', 'mb', 'threads' ]
});

var callSpeedtestStatus = rpc.declare({
	object: 'luci.node-quality',
	method: 'speedtest_status'
});

var callCheckUpdate = rpc.declare({
	object: 'luci.node-quality',
	method: 'check_update'
});

var callUpdateStatus = rpc.declare({
	object: 'luci.node-quality',
	method: 'update_status'
});

var callApplyUpdate = rpc.declare({
	object: 'luci.node-quality',
	method: 'apply_update',
	params: [ 'force' ]
});

var TIER_ORDER = ['T1', 'T2', 'T3', 'T4a', 'T4b', 'T4c', 'T5', 'T6'];
var TIER_DESC = {
	T1: '住宅纯净',
	T2: '商宽/移动',
	T3: '机房干净',
	T4a: '轻度标记',
	T4b: '机房代理',
	T4c: '高风险',
	T5: '未识别',
	T6: '超时/不通'
};
var TYPE_MAP = {
	residential: '住宅',
	business: '商宽',
	mobile: '移动',
	hosting: '机房',
	unknown: '未知',
	offline: '离线'
};
var STAGE_MAP = {
	idle: '空闲',
	starting_sandbox: '启动隔离沙盒',
	discovering: '发现节点',
	delay: '并发测延迟',
	probe_ip: '探测出口 IP 和网页响应',
	query_quality: '6 源质量判定',
	speedtest: '决赛圈测速',
	scoring: '综合评分',
	reloading: '校验顺位与热重载',
	error: '上次执行异常'
};
var REGION_STRATEGY_MAP = {
	weighted_fallback: '综合评分顺位',
	latency_first: '低延迟优先',
	balanced: '均衡降档',
	purity_first: '严格纯净度'
};
var AI_STRATEGY_MAP = {
	purity_balanced: '纯净优先·低速或不稳让位',
	purity_strict: '严格纯净度',
	weighted: '综合评分'
};
var REGION_STRATEGY_HINT = {
	weighted_fallback: '按纯净度、延迟和下载速度评分。网页响应慢会降低延迟和速度得分，失败、抖动和反复慢响应会额外扣分。',
	latency_first: '保持 Mihomo 原生 URL-Test 实时择优（不锁固定顺位），仅依赖低延迟自动切换。',
	balanced: '按纯净度分层，延迟和稳定性明显落后时降档。',
	purity_first: '严格按 8 档 IP 纯净度由高到低回退，优先保证最高纯净度出口。'
};
var AI_STRATEGY_HINT = {
	purity_balanced: '优先选择纯净出口。低速或不稳定时允许降档，T1 至 T3 仍优先于风险节点。',
	purity_strict: '仅在相同纯净度档位内按综合分和稳定性优选。',
	weighted: '按纯净度、AI 延迟和下载速度评分，结合 AI 请求的历史成功率、抖动和慢响应比例。'
};
var UPDATE_STAGE_MAP = {
	idle: '空闲',
	checking: '查询最新版本',
	downloading: '下载安装包',
	verifying: '校验 SHA-256',
	installing: '正在安装',
	done: '更新完成',
	error: '更新失败'
};

return view.extend({
	handleSaveApply: null,
	handleSave: null,
	handleReset: null,

	load: function() {
		return Promise.all([
			callStatus().catch(function(e) { return { ok: false, error: String(e) }; }),
			callOrders().catch(function(e) { return { ok: false, profiles: {} }; }),
			callGetConfig().catch(function(e) { return { ok: false }; }),
			callLog(150).catch(function() { return { ok: true, content: '' }; }),
			callSpeedtestStatus().catch(function() { return { ok: false, active_choices: [] }; })
		]);
	},

	render: function(results) {
		var self = this;
		var spStatusRes = results[4] || {};
		var initSpeedtest = spStatusRes.speedtest || (results[0] && results[0].speedtest) || null;
		var initChoices = Array.isArray(spStatusRes.active_choices) ? spStatusRes.active_choices : [];
		var defaultSpeedGroup = '节点选择';
		if (initChoices.length > 0 && !initChoices.some(function(c) { return c.group === defaultSpeedGroup; })) {
			defaultSpeedGroup = initChoices[0].group;
		}
		this.state = {
			status: results[0] || {},
			orders: results[1] || { profiles: {} },
			config: (results[2] && results[2].config) || null,
			configError: (results[2] && results[2].error) || '',
			logText: (results[3] && results[3].content) || '',
			speedtest: initSpeedtest,
			activeChoices: initChoices,
			selectedSpeedGroup: defaultSpeedGroup,
			wasSpeedtesting: !!(initSpeedtest && initSpeedtest.running),
			activeTab: 'board',
			activeProfile: '',
			filterRegion: 'ALL',
			filterTier: 'ALL',
			filterRisk: 'ALL',
			searchText: '',
			sortKey: 'rank',
			sortAsc: true,
			feedback: null,
			wasRunning: false,
			checkingUpdate: false,
			updateInfo: null,
			updateProgress: null,
			wasUpdating: false
		};

		var plist = this.getProfileList();
		var act = (this.state.orders && this.state.orders.active_profile) || (this.state.status && this.state.status.active_profile) || '';
		var hasAct = act && plist.some(function(p) { return p.name === act; });
		this.state.activeProfile = hasAct ? act : (plist.length > 0 ? plist[0].name : '');
		this.state.wasRunning = !!(this.state.status && this.state.status.state && this.state.status.state.running);

		var root = E('div', { 'class': 'nq-root' }, [
			E('link', { 'rel': 'stylesheet', 'href': L.resource('node-quality/style.css') })
		]);
		this.rootEl = root;
		this.headerEl = E('div');
		this.bannerEl = E('div');
		this.tabsEl = E('div', { 'class': 'nq-tabs' });
		this.bodyEl = E('div');

		root.appendChild(this.headerEl);
		root.appendChild(this.bannerEl);
		root.appendChild(this.tabsEl);
		root.appendChild(this.bodyEl);

		this.renderAll();

		poll.add(function() {
			return callStatus().then(function(st) {
				if (!st || !st.ok) return;
				var nowRunning = !!(st.state && st.state.running);
				var finishedJustNow = self.state.wasRunning && !nowRunning;
				var sp = st.speedtest || null;
				var nowSpRunning = !!(sp && sp.running);
				var spFinishedJustNow = self.state.wasSpeedtesting && !nowSpRunning;
				self.state.status = st;
				self.state.wasRunning = nowRunning;
				if (sp) self.state.speedtest = sp;
				self.state.wasSpeedtesting = nowSpRunning;
				if (spFinishedJustNow) {
					self.state.feedback = self.formatSpeedtestFeedback(sp);
				}
				self.renderHeader();
				self.renderBanner();
				if (finishedJustNow || nowRunning || spFinishedJustNow) {
					callLog(150).then(function(lg) {
						if (lg && lg.ok) {
							self.state.logText = lg.content || '';
							if (self.state.activeTab === 'log') self.renderBody();
						}
					}).catch(function() {});
				}
				if (finishedJustNow || spFinishedJustNow) {
					Promise.all([
						callOrders().catch(function() { return null; }),
						callSpeedtestStatus().catch(function() { return null; })
					]).then(function(pair) {
						var ord = pair[0];
						var spRes = pair[1];
						if (ord && ord.ok) {
							self.state.orders = ord;
							var plist2 = self.getProfileList();
							var stillExists = self.state.activeProfile && plist2.some(function(p) { return p.name === self.state.activeProfile; });
							if (!stillExists && plist2.length > 0) {
								var act2 = ord.active_profile || '';
								self.state.activeProfile = plist2.some(function(p) { return p.name === act2; }) ? act2 : plist2[0].name;
							}
						}
						if (spRes && spRes.ok) {
							if (spRes.speedtest) self.state.speedtest = spRes.speedtest;
							if (Array.isArray(spRes.active_choices)) self.state.activeChoices = spRes.active_choices;
						}
						self.renderAll();
					}).catch(function() {});
				}
			}).catch(function() {});
		}, 2);

		poll.add(function() {
			if (!self.state.wasUpdating && !(self.state.updateProgress && self.state.updateProgress.running)) {
				return Promise.resolve();
			}
			return callUpdateStatus().then(function(res) {
				if (!res || !res.ok || !res.update) return;
				var up = res.update;
				var still = !!up.running;
				self.state.updateProgress = up;
				if (self.state.wasUpdating && !still) {
					self.state.wasUpdating = false;
					if (up.stage === 'done') {
						self.state.updateInfo = null;
						self.state.feedback = { type: 'ok', text: up.message || '更新完成，请刷新页面生效' };
					} else if (up.error) {
						self.state.feedback = { type: 'err', text: '更新失败：' + up.error };
					}
					callStatus().then(function(st) {
						if (st && st.ok) self.state.status = st;
						self.renderHeader();
						self.renderBanner();
					}).catch(function() { self.renderBanner(); });
				} else {
					self.renderHeader();
					self.renderBanner();
				}
			}).catch(function() {});
		}, 2);

		return root;
	},

	getProfileList: function() {
		var ord = this.state.orders || {};
		var avail = Array.isArray(ord.available_profiles) ? ord.available_profiles : [];
		var profiles = ord.profiles || {};
		var active = ord.active_profile || (this.state.status && this.state.status.active_profile) || '';
		var list = [];
		var seen = {};

		avail.forEach(function(item) {
			if (!item || !item.name || seen[item.name]) return;
			seen[item.name] = true;
			var doc = profiles[item.name];
			list.push({
				name: item.name,
				is_active: !!item.is_active || (active && item.name === active),
				has_order: !!doc || !!item.has_order,
				updated_at: (doc && doc.updated_at) || item.updated_at || '',
				node_count: doc && Array.isArray(doc.summary) ? doc.summary.length : (item.node_count || 0),
				available: true
			});
		});

		Object.keys(profiles).forEach(function(name) {
			if (seen[name]) return;
			seen[name] = true;
			var doc = profiles[name];
			list.push({
				name: name,
				is_active: !!(active && name === active),
				has_order: true,
				updated_at: (doc && doc.updated_at) || '',
				node_count: doc && Array.isArray(doc.summary) ? doc.summary.length : 0,
				available: !!(active && name === active)
			});
		});

		return list;
	},

	getSelectedProfileMeta: function() {
		var plist = this.getProfileList();
		for (var i = 0; i < plist.length; i++) {
			if (plist[i].name === this.state.activeProfile) return plist[i];
		}
		return null;
	},

	getCurrentProfile: function() {
		var profiles = (this.state.orders && this.state.orders.profiles) || {};
		return profiles[this.state.activeProfile] || null;
	},

	formatSpeedtestFeedback: function(sp) {
		if (!sp) return { type: 'info', text: '测速已结束' };
		var label = (sp.chain && sp.chain.length > 1) ? sp.chain.join(' → ') : (sp.resolved_node || sp.target || '节点');
		if (sp.result && sp.result.ok) {
			var mbps = Number(sp.result.speed_mbps || 0);
			var mbs = (mbps / 8).toFixed(1);
			var usedMb = ((sp.result.bytes || 0) / 1048576).toFixed(1);
			var ttfb = sp.result.ttfb_ms != null ? (sp.result.ttfb_ms + ' ms') : '-';
			var thTxt = sp.result.threads ? (sp.result.threads + ' 线程 · ') : '';
			return {
				type: 'ok',
				text: '测速完成：' + label + ' · ' + thTxt + mbps.toFixed(1) + ' Mbps (' + mbs + ' MB/s) · TTFB ' + ttfb + ' · 消耗 ' + usedMb + ' MB'
			};
		}
		return {
			type: 'err',
			text: '测速失败（' + label + '）：' + (sp.error || (sp.result && sp.result.error) || '连接超时或无响应')
		};
	},

	triggerSpeedtest: function(opts) {
		var self = this;
		var group = (opts && opts.group) ? String(opts.group) : '';
		var node = (opts && opts.node) ? String(opts.node) : '';
		var label = node ? ('节点「' + node + '」') : ('策略组「' + (group || '节点选择') + '」当前出口');
		this.state.feedback = { type: 'info', text: '正在启动' + label + '测速（隔离探测槽执行，不影响当前上网）...' };
		this.renderBanner();
		callSpeedtest(node ? '' : (group || '节点选择'), node, 0, 0, 0).then(function(res) {
			if (res && res.ok && res.started) {
				self.state.wasSpeedtesting = true;
				self.state.speedtest = {
					running: true,
					target: node || group || '节点选择',
					resolved_node: node || '',
					chain: node ? [node] : []
				};
				self.state.feedback = null;
			} else if (res && res.ok) {
				self.state.feedback = { type: 'info', text: res.message || '已有测速或巡检任务正在执行' };
			} else {
				self.state.feedback = { type: 'err', text: (res && res.error) || '启动测速失败' };
			}
			self.renderHeader();
			self.renderBanner();
			self.renderBody();
		}).catch(function(err) {
			self.state.feedback = { type: 'err', text: '测速调用失败: ' + String(err) };
			self.renderBanner();
		});
	},

	triggerRun: function(opts) {
		var self = this;
		var forceRefresh = !!(opts && opts.forceRefresh);
		var allProfiles = !!(opts && opts.allProfiles);
		var targetProfile = (opts && opts.profile) ? String(opts.profile) : '';

		var startHint;
		if (allProfiles) {
			startHint = '正在启动全部订阅检测（非当前订阅自动走隔离沙盒，全屋零断网）...';
		} else if (targetProfile) {
			var active = (this.state.orders && this.state.orders.active_profile) || (this.state.status && this.state.status.active_profile) || '';
			var isSandbox = active && targetProfile !== active;
			if (forceRefresh) {
				startHint = '正在启动订阅「' + targetProfile + '」强制刷新' + (isSandbox ? '（隔离沙盒，不影响当前上网）' : '（忽略 72h 缓存）') + '...';
			} else {
				startHint = '正在启动订阅「' + targetProfile + '」检测' + (isSandbox ? '（隔离沙盒，不影响当前上网）' : '') + '...';
			}
		} else {
			startHint = forceRefresh ? '正在启动强制刷新（忽略 72h 缓存）...' : '正在启动节点质量检测...';
		}

		this.state.feedback = { type: 'info', text: startHint };
		this.renderBanner();
		callTrigger(forceRefresh, false, false, allProfiles ? '' : targetProfile, allProfiles).then(function(res) {
			if (res && res.ok) {
				self.state.wasRunning = true;
				self.state.feedback = { type: 'ok', text: res.message || '检测任务已启动，正在后台执行...' };
			} else {
				self.state.feedback = { type: 'err', text: (res && res.error) || '启动失败' };
			}
			return callStatus();
		}).then(function(st) {
			if (st && st.ok) self.state.status = st;
			self.renderHeader();
			self.renderBanner();
		}).catch(function(err) {
			self.state.feedback = { type: 'err', text: '调用失败: ' + String(err) };
			self.renderBanner();
		});
	},

	checkUpdate: function() {
		var self = this;
		this.state.checkingUpdate = true;
		this.state.updateInfo = null;
		this.state.feedback = { type: 'info', text: '正在连接 GitHub Releases 检查新版本...' };
		this.renderHeader();
		this.renderBanner();
		callCheckUpdate().then(function(res) {
			self.state.checkingUpdate = false;
			if (!res || !res.ok) {
				self.state.feedback = { type: 'err', text: '检查更新失败：' + ((res && res.error) || '请求异常') };
			} else if (res.has_update) {
				self.state.updateInfo = res;
				self.state.feedback = null;
			} else if (res.is_downgrade) {
				self.state.feedback = { type: 'ok', text: '当前版本 v' + res.current_version + ' 高于远端 Release v' + res.latest_version };
			} else {
				self.state.feedback = { type: 'ok', text: '当前 v' + res.current_version + ' 已是最新版本（架构 ' + (res.arch || '-') + '）' };
			}
			self.renderHeader();
			self.renderBanner();
		}).catch(function(err) {
			self.state.checkingUpdate = false;
			self.state.feedback = { type: 'err', text: '检查更新异常：' + String(err) };
			self.renderHeader();
			self.renderBanner();
		});
	},

	applyUpdate: function() {
		var self = this;
		var info = this.state.updateInfo;
		var label = info ? ('v' + info.latest_version) : '最新版本';
		if (!window.confirm('确认从 GitHub 下载并安装 ' + label + '？升级过程会强制校验 SHA-256，保留当前配置与缓存。')) {
			return;
		}
		this.state.wasUpdating = true;
		this.state.updateProgress = { running: true, stage: 'checking', message: '正在启动在线更新...' };
		this.state.feedback = null;
		this.renderHeader();
		this.renderBanner();
		callApplyUpdate(false).then(function(res) {
			if (!res || !res.ok) {
				self.state.wasUpdating = false;
				self.state.updateProgress = null;
				self.state.feedback = { type: 'err', text: '启动更新失败：' + ((res && res.error) || '未知错误') };
			}
			self.renderHeader();
			self.renderBanner();
		}).catch(function(err) {
			self.state.wasUpdating = false;
			self.state.updateProgress = null;
			self.state.feedback = { type: 'err', text: '启动更新异常：' + String(err) };
			self.renderHeader();
			self.renderBanner();
		});
	},

	renderAll: function() {
		this.renderHeader();
		this.renderBanner();
		this.renderTabs();
		this.renderBody();
	},

	renderHeader: function() {
		var self = this;
		var st = this.state.status || {};
		var runSt = st.state || {};
		var isRunning = !!runSt.running;
		var zashUrl = window.location.protocol + '//' + window.location.hostname + ':9090/ui/zashboard/';

		var plist = this.getProfileList();
		var availCount = plist.filter(function(p) { return p.available; }).length || st.available_profiles_count || 0;
		var selectedMeta = this.getSelectedProfileMeta();
		var selectedName = (selectedMeta && selectedMeta.available) ? selectedMeta.name : '';
		var selectedIsSandbox = !!(selectedName && st.active_profile && selectedName !== st.active_profile);

		var metaItems = [
			'当前生效：' + (st.active_profile || '-'),
			'可用订阅：' + availCount + ' 份',
			'地区策略：' + (REGION_STRATEGY_MAP[st.region_strategy] || '综合评分顺位'),
			'AI 策略：' + (AI_STRATEGY_MAP[st.ai_strategy] || '纯净优先·低速让位'),
			'内核：' + (st.clash_running ? ('运行中 (PID ' + st.clash_pid + ')') : '未运行'),
			'并发槽：' + (st.ready_slots || 0) + ' 路',
			'每日定时：' + (st.cron || '-'),
			'IP 缓存：' + (st.cache_entries || 0) + ' 条',
			'速度缓存：' + (st.speed_cache_entries || 0) + ' 条',
			'v' + (st.version || '1.5.0')
		];

		var isUpdating = !!(this.state.wasUpdating || (this.state.updateProgress && this.state.updateProgress.running));
		var isSpeedtesting = !!(this.state.wasSpeedtesting || (this.state.speedtest && this.state.speedtest.running));
		var busy = isRunning || isUpdating || isSpeedtesting;

		var runLabel = isRunning ? '检测中...' : (selectedIsSandbox ? '沙盒检测此订阅' : '检测此订阅');
		var btnRun = E('button', {
			'class': 'nq-btn nq-btn-primary',
			'title': selectedIsSandbox
				? ('在隔离沙盒中检测「' + selectedName + '」，不切换不重启 OpenClash')
				: ('检测订阅「' + (selectedName || st.active_profile || '当前') + '」'),
			'disabled': busy ? 'disabled' : null,
			'click': function() { self.triggerRun({ forceRefresh: false, profile: selectedName }); }
		}, runLabel);

		var btnForce = E('button', {
			'class': 'nq-btn',
			'title': '忽略 IP 与速度缓存，重新执行完整探测与决赛圈测速',
			'disabled': busy ? 'disabled' : null,
			'click': function() { self.triggerRun({ forceRefresh: true, profile: selectedName }); }
		}, '强制刷新');

		var actionBtns = [btnRun, btnForce];

		if (availCount > 1) {
			actionBtns.push(E('button', {
				'class': 'nq-btn',
				'title': '依次检测全部 ' + availCount + ' 份订阅，非当前订阅自动走隔离沙盒，不影响上网',
				'disabled': busy ? 'disabled' : null,
				'click': function() { self.triggerRun({ forceRefresh: false, allProfiles: true }); }
			}, '检测全部'));
		}

		// 当前出口快速测速（支持下拉选策略组，隔离探测槽流式限流）
		var speedCtrlChildren = [];
		var choices = Array.isArray(this.state.activeChoices) ? this.state.activeChoices : [];
		if (choices.length > 0) {
			var selGrp = this.state.selectedSpeedGroup || choices[0].group;
			speedCtrlChildren.push(E('select', {
				'class': 'nq-select nq-speed-sel',
				'title': '选择要测试当前落地出口的策略组',
				'disabled': busy ? 'disabled' : null,
				'change': function(ev) { self.state.selectedSpeedGroup = ev.target.value; }
			}, choices.map(function(c) {
				var optLabel = c.group + ' (' + c.node + ')';
				return E('option', { 'value': c.group, 'selected': c.group === selGrp ? 'selected' : null }, optLabel);
			})));
		}
		speedCtrlChildren.push(E('button', {
			'class': 'nq-btn',
			'title': '经隔离探测槽对所选策略组当前实际落地节点执行流式限流测速',
			'disabled': (busy || !st.clash_running) ? 'disabled' : null,
			'click': function() {
				var grp = self.state.selectedSpeedGroup || (choices.length > 0 ? choices[0].group : '节点选择');
				self.triggerSpeedtest({ group: grp });
			}
		}, isSpeedtesting ? '测速中...' : '测当前网速'));
		actionBtns.push(E('span', { 'class': 'nq-speed-ctrl' }, speedCtrlChildren));

		var btnUpdate = E('button', {
			'class': 'nq-btn',
			'disabled': (this.state.checkingUpdate || isUpdating) ? 'disabled' : null,
			'click': function() { self.checkUpdate(); }
		}, isUpdating ? '更新中...' : (this.state.checkingUpdate ? '检查中...' : '检查更新'));

		var btnZash = E('a', {
			'class': 'nq-btn',
			'href': zashUrl,
			'target': '_blank',
			'rel': 'noopener'
		}, 'Zashboard');

		actionBtns.push(btnUpdate, btnZash);

		var node = E('div', { 'class': 'nq-header' }, [
			E('div', { 'class': 'nq-title-group' }, [
				E('h2', {}, '节点质量优选'),
				E('div', { 'class': 'nq-meta' }, metaItems.map(function(t) { return E('span', {}, t); }))
			]),
			E('div', { 'class': 'nq-actions' }, actionBtns)
		]);

		this.headerEl.innerHTML = '';
		this.headerEl.appendChild(node);
	},

	renderBanner: function() {
		var self = this;
		var st = this.state.status || {};
		var runSt = st.state || {};
		var up = this.state.updateProgress;
		this.bannerEl.innerHTML = '';

		if (st.config_error) {
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner nq-err' }, '配置异常：' + st.config_error));
			return;
		}
		if (up && up.running) {
			var uLabel = UPDATE_STAGE_MAP[up.stage] || up.stage || '更新中';
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner' }, [
				E('span', {}, '在线更新：' + uLabel + (up.message ? (' · ' + up.message) : ''))
			]));
			return;
		}
		if (this.state.updateInfo && this.state.updateInfo.has_update) {
			var info = this.state.updateInfo;
			var szMb = info.asset_size ? (' (' + (info.asset_size / 1048576).toFixed(2) + ' MB)') : '';
			var actions = [
				E('button', {
					'class': 'nq-btn nq-btn-primary',
					'click': function() { self.applyUpdate(); }
				}, '立即更新至 v' + info.latest_version)
			];
			if (info.release_url) {
				actions.push(E('a', {
					'class': 'nq-btn',
					'href': info.release_url,
					'target': '_blank',
					'rel': 'noopener'
				}, '查看说明'));
			}
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner nq-ok' }, [
				E('span', {}, '发现新版本 v' + info.latest_version + '（当前 v' + info.current_version + '）· ' + (info.asset_name || '缺少匹配架构包') + szMb),
				E('div', { 'class': 'nq-actions' }, actions)
			]));
			return;
		}
		if (runSt.running) {
			var pct = runSt.total > 0 ? Math.min(100, Math.round((runSt.done / runSt.total) * 100)) : 12;
			var stageLabel = STAGE_MAP[runSt.stage] || runSt.stage || '执行中';
			var progText = runSt.total > 0 ? (stageLabel + ' (' + runSt.done + ' / ' + runSt.total + ')') : stageLabel;
			var modeTag = runSt.mode === 'sandbox' ? ' [隔离沙盒]' : (runSt.mode === 'live' ? ' [现网]' : '');
			var batchTag = (runSt.batch_total && runSt.batch_total > 1) ? (' (' + (runSt.batch_index || 1) + '/' + runSt.batch_total + ')') : '';
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner' }, [
				E('span', {}, '正在检测 ' + (runSt.profile || '') + modeTag + batchTag + ' · ' + progText),
				E('div', { 'class': 'nq-progress-wrap' }, [
					E('div', { 'class': 'nq-progress-bar', 'style': 'width:' + pct + '%' })
				])
			]));
			return;
		}
		var sp = this.state.speedtest;
		if (sp && sp.running) {
			var spLabel = (sp.chain && sp.chain.length > 1) ? sp.chain.join(' → ') : (sp.resolved_node || sp.target || '当前出口');
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner' }, [
				E('span', {}, '正在测速：' + spLabel + ' · 隔离探测槽流式限流中，不影响日常上网...'),
				E('div', { 'class': 'nq-progress-wrap' }, [
					E('div', { 'class': 'nq-progress-bar', 'style': 'width:62%' })
				])
			]));
			return;
		}
		if (this.state.feedback) {
			var cls = this.state.feedback.type === 'err' ? 'nq-banner nq-err' : (this.state.feedback.type === 'ok' ? 'nq-banner nq-ok' : 'nq-banner');
			this.bannerEl.appendChild(E('div', { 'class': cls }, this.state.feedback.text));
			return;
		}
		if (runSt.last_error) {
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner nq-err' }, '上次检测失败 (' + (runSt.finished_at || '') + ')：' + runSt.last_error));
		} else if (runSt.last_result) {
			this.bannerEl.appendChild(E('div', { 'class': 'nq-banner nq-ok' }, '最近结果 (' + (runSt.finished_at || '') + ')：' + runSt.last_result));
		}
	},

	renderTabs: function() {
		var self = this;
		var tabs = [
			{ id: 'board', label: '质量看板' },
			{ id: 'settings', label: '运行设置' },
			{ id: 'log', label: '运行日志' }
		];
		this.tabsEl.innerHTML = '';
		tabs.forEach(function(t) {
			self.tabsEl.appendChild(E('button', {
				'class': 'nq-tab' + (self.state.activeTab === t.id ? ' active' : ''),
				'click': function() {
					self.state.activeTab = t.id;
					self.state.feedback = null;
					self.renderTabs();
					self.renderBanner();
					if (t.id === 'log') {
						callLog(150).then(function(lg) {
							if (lg && lg.ok) self.state.logText = lg.content || '';
							self.renderBody();
						}).catch(function() { self.renderBody(); });
					} else {
						self.renderBody();
					}
				}
			}, t.label));
		});
	},

	renderBody: function() {
		this.bodyEl.innerHTML = '';
		if (this.state.activeTab === 'board') {
			this.renderBoard();
		} else if (this.state.activeTab === 'settings') {
			this.renderSettings();
		} else {
			this.renderLog();
		}
	},

	renderBoard: function() {
		var self = this;
		var plist = this.getProfileList();
		var st = this.state.status || {};
		var isRunning = !!(st.state && st.state.running);
		var isUpdating = !!(this.state.wasUpdating || (this.state.updateProgress && this.state.updateProgress.running));

		if (plist.length > 0) {
			var pBar = E('div', { 'class': 'nq-panel nq-profile-bar' }, [
				E('div', { 'class': 'nq-profile-head' }, [
					E('span', { 'class': 'nq-profile-label' }, '订阅切换'),
					E('span', { 'class': 'nq-profile-hint' }, '可自由切换查看或沙盒检测任意订阅，不切换也不重启 OpenClash')
				]),
				E('div', { 'class': 'nq-pills' }, plist.map(function(pm) {
					var isSel = self.state.activeProfile === pm.name;
					var children = [
						E('span', { 'class': 'nq-dot ' + (pm.has_order ? 'nq-dot-ok' : 'nq-dot-none') }),
						E('span', {}, pm.name)
					];
					if (pm.is_active) {
						children.push(E('span', { 'class': 'nq-pill-tag' }, '当前'));
					}
					if (pm.has_order) {
						children.push(E('span', { 'class': 'nq-pill-cnt' }, pm.node_count + '节点'));
					} else {
						children.push(E('span', { 'class': 'nq-pill-cnt' }, '未测'));
					}
					return E('button', {
						'class': 'nq-pill' + (isSel ? ' active' : ''),
						'title': pm.has_order ? ('最近检测：' + (pm.updated_at || '-')) : '尚未检测，选中后可点击沙盒检测',
						'click': function() {
							self.state.activeProfile = pm.name;
							self.state.filterRegion = 'ALL';
							self.state.filterTier = 'ALL';
							self.state.filterRisk = 'ALL';
							self.renderHeader();
							self.renderBody();
						}
					}, children);
				}))
			]);
			this.bodyEl.appendChild(pBar);
		}

		var cur = this.getCurrentProfile();
		var selMeta = this.getSelectedProfileMeta();
		if (!cur) {
			var emptyChildren;
			if (selMeta && selMeta.available) {
				var isSandbox = !selMeta.is_active;
				emptyChildren = [
					E('div', { 'class': 'nq-empty' }, [
						E('div', {}, '订阅「' + selMeta.name + '」尚未进行质量检测。'),
						E('div', { 'style': 'margin-top:6px;font-size:12px;' }, isSandbox
							? '点击下方按钮将自动启动仅回环隔离沙盒完成 8 档纯净度分析，全程不影响当前 OpenClash 与全屋上网。'
							: '点击下方按钮开始对当前生效订阅进行首轮 8 档纯净度分析。'),
						E('div', { 'class': 'nq-empty-actions' }, [
							E('button', {
								'class': 'nq-btn nq-btn-primary',
								'disabled': (isRunning || isUpdating) ? 'disabled' : null,
								'click': function() { self.triggerRun({ forceRefresh: false, profile: selMeta.name }); }
							}, isRunning ? '检测中...' : (isSandbox ? ('沙盒检测「' + selMeta.name + '」') : ('立即检测「' + selMeta.name + '」')))
						])
					])
				];
			} else {
				emptyChildren = [
					E('div', { 'class': 'nq-empty' }, '暂无检测数据，点击右上角「检测此订阅」开始首轮 8 档纯净度分析。')
				];
			}
			this.bodyEl.appendChild(E('div', { 'class': 'nq-panel' }, emptyChildren));
			return;
		}

		// 1. 8 档统计卡片
		var counts = {};
		TIER_ORDER.forEach(function(t) { counts[t] = 0; });
		(cur.summary || []).forEach(function(r) { counts[r.tier] = (counts[r.tier] || 0) + 1; });

		var cards = [{ key: 'ALL', label: '正式节点总数', val: (cur.summary || []).length, tier: null }];
		TIER_ORDER.forEach(function(t) {
			if (counts[t] > 0 || t === 'T1' || t === 'T2' || t === 'T3' || t === 'T4c') {
				cards.push({ key: t, label: TIER_DESC[t], val: counts[t], tier: t });
			}
		});

		this.bodyEl.appendChild(E('div', { 'class': 'nq-stats' }, cards.map(function(c) {
			return E('button', {
				'class': 'nq-stat' + (self.state.filterTier === c.key ? ' selected' : ''),
				'click': function() {
					self.state.filterTier = (self.state.filterTier === c.key && c.key !== 'ALL') ? 'ALL' : c.key;
					self.renderBody();
				}
			}, [
				E('div', { 'class': 'nq-stat-head' }, [
					E('span', {}, c.label),
					c.tier ? E('span', { 'class': 'nq-badge nq-b-' + c.tier }, c.tier) : E('span', {}, '')
				]),
				E('div', { 'class': 'nq-stat-num' }, String(c.val))
			]);
		})));

		// 2. 两栏卡片：AI 固定顺位 + 地区动态分层
		var smap = {};
		(cur.summary || []).forEach(function(r) { smap[r.name] = r; });

		var aiOrder = ['美国-AI-自动', '日本-AI-自动', '新加坡-AI-自动'];
		var aiKeys = aiOrder.filter(function(k) { return cur.ai && cur.ai[k]; });
		Object.keys(cur.ai || {}).forEach(function(k) { if (aiKeys.indexOf(k) < 0) aiKeys.push(k); });

		var docAiStrat = cur.ai_strategy || 'purity_balanced';
		var cfgAiStrat = (this.state.config && this.state.config.ai_strategy) || st.ai_strategy || docAiStrat;
		var aiSubTitle = 'Fallback · ' + (AI_STRATEGY_MAP[docAiStrat] || '纯净优先·低速让位');
		if (cfgAiStrat !== docAiStrat) {
			aiSubTitle += ' · 已设为' + (AI_STRATEGY_MAP[cfgAiStrat] || cfgAiStrat) + '，待下次检测生效';
		}

		var aiBox = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, 'AI 固定顺位组'),
				E('small', {}, aiSubTitle)
			])
		]);
		if (aiKeys.length === 0) {
			aiBox.appendChild(E('div', { 'class': 'nq-empty' }, '暂无 AI 组数据'));
		} else {
			aiKeys.forEach(function(k) {
				var list = cur.ai[k] || [];
				var item = E('div', { 'class': 'nq-group-item' }, [
					E('div', { 'class': 'nq-group-head' }, [
						E('span', {}, k),
						E('span', { 'class': 'nq-tag' }, 'Fallback · ' + list.length + ' 节点')
					])
				]);
				list.slice(0, 4).forEach(function(nm, idx) {
					var info = smap[nm] || {};
					var tier = info.tier || 'T5';
					var dtxt = info.ai_delay != null ? (info.ai_delay + ' ms') : (info.delay != null ? (info.delay + ' ms') : '-');
					var spTxt = info.speed_mbps != null ? (Number(info.speed_mbps).toFixed(1) + ' Mbps') : '';
					var metricEls = [];
					if (spTxt) metricEls.push(E('span', { 'class': 'nq-mono ' + self.speedClass(info.speed_mbps) }, spTxt));
					metricEls.push(E('span', { 'class': 'nq-mono' }, dtxt));
					item.appendChild(E('div', { 'class': 'nq-ai-row' }, [
						E('span', { 'class': 'nq-rank-num' + (idx === 0 ? ' first' : '') }, String(idx + 1)),
						E('span', { 'class': 'nq-badge nq-b-' + tier }, tier),
						E('span', {}, nm),
						E('span', { 'class': 'nq-row-metrics' }, metricEls)
					]));
				});
				aiBox.appendChild(item);
			});
		}

		var regOrder = ['新加坡-自动', '日本-自动', '美国-自动', '香港-自动', '台湾-自动', '越南-自动'];
		var regKeys = regOrder.filter(function(k) {
			return (cur.region_orders && cur.region_orders[k]) || (cur.regions && cur.regions[k]);
		});
		Object.keys(cur.region_orders || {}).forEach(function(k) { if (regKeys.indexOf(k) < 0) regKeys.push(k); });
		Object.keys(cur.regions || {}).forEach(function(k) { if (regKeys.indexOf(k) < 0) regKeys.push(k); });

		var docStrategy = cur.region_strategy || 'purity_first';
		var cfgStrategy = (this.state.config && this.state.config.region_strategy) || st.region_strategy || docStrategy;
		var spTested = (cur.stats && cur.stats.speed_tested) || 0;
		var spCached = (cur.stats && cur.stats.speed_cache_hits) || 0;
		var spNote = (spTested > 0 || spCached > 0) ? (' · 测速 ' + spTested + ' / 缓存 ' + spCached) : '';
		var regSubTitle = docStrategy === 'weighted_fallback'
			? ('综合顺位（含响应速度和稳定性）' + spNote + ' · ' + (cur.updated_at || '-'))
			: (docStrategy === 'latency_first'
				? ('低延迟优先 · 仅左侧 AI 组锁定纯净度 · ' + (cur.updated_at || '-'))
				: (docStrategy === 'balanced'
					? ('均衡模式 · 高延迟自动降档 · ' + (cur.updated_at || '-'))
					: ('检测时间：' + (cur.updated_at || '-'))));
		if (cfgStrategy !== docStrategy) {
			regSubTitle += ' · 已设为' + (REGION_STRATEGY_MAP[cfgStrategy] || cfgStrategy) + '，待下次检测生效';
		}

		var regTitle = docStrategy === 'weighted_fallback'
			? '地区自动组（综合评分顺位）'
			: (docStrategy === 'latency_first' ? '地区自动组（低延迟优先）' : '地区自动分层');

		var regBox = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, regTitle),
				E('small', {}, regSubTitle)
			])
		]);
		if (regKeys.length === 0) {
			regBox.appendChild(E('div', { 'class': 'nq-empty' }, '暂无地区分组数据'));
		} else {
			regKeys.forEach(function(k) {
				var tiers = (cur.regions && cur.regions[k]) || [];
				if (docStrategy === 'weighted_fallback') {
					var ordered = (cur.region_orders && cur.region_orders[k]) || [];
					if (ordered.length === 0) {
						tiers.forEach(function(td) {
							(td.nodes || []).forEach(function(nm) { ordered.push(nm); });
						});
					}
					var item = E('div', { 'class': 'nq-group-item' }, [
						E('div', { 'class': 'nq-group-head' }, [
							E('span', {}, k),
							E('span', { 'class': 'nq-tag' }, 'Fallback · ' + ordered.length + ' 节点')
						])
					]);
					ordered.slice(0, 3).forEach(function(nm, idx) {
						var info = smap[nm] || {};
						var tier = info.tier || 'T5';
						var scoreTxt = info.composite_score != null ? (Number(info.composite_score).toFixed(1) + '分') : '';
						var spTxt = info.speed_mbps != null ? (Number(info.speed_mbps).toFixed(1) + ' Mbps') : '';
						var dtxt = info.delay != null ? (info.delay + ' ms') : '-';
						var mEls = [];
						if (scoreTxt) mEls.push(E('span', { 'class': 'nq-mono nq-score-val' }, scoreTxt));
						if (spTxt) mEls.push(E('span', { 'class': 'nq-mono ' + self.speedClass(info.speed_mbps) }, spTxt));
						mEls.push(E('span', { 'class': 'nq-mono' }, dtxt));
						item.appendChild(E('div', { 'class': 'nq-ai-row' }, [
							E('span', { 'class': 'nq-rank-num' + (idx === 0 ? ' first' : '') }, String(idx + 1)),
							E('span', { 'class': 'nq-badge nq-b-' + tier }, tier),
							E('span', {}, nm),
							E('span', { 'class': 'nq-row-metrics' }, mEls)
						]));
					});
					regBox.appendChild(item);
					return;
				}
				var mode = docStrategy === 'latency_first'
					? 'URL-Test · 低延迟优先'
					: (tiers.length >= 2 ? ('Fallback · ' + tiers.length + ' 级回退') : 'URL-Test · 同档直选');
				var chainChildren = [];
				tiers.forEach(function(td, idx) {
					if (idx > 0 && docStrategy !== 'latency_first') {
						chainChildren.push(E('span', { 'style': 'color:var(--nq-muted)' }, '→'));
					}
					var cnt = (td.nodes || []).length;
					var lbl = docStrategy === 'latency_first'
						? (cnt + ' 节点')
						: (cnt === 1 ? td.nodes[0] : ((TIER_DESC[td.tier] || td.tier) + '池 (' + cnt + ')'));
					chainChildren.push(E('span', { 'class': 'nq-badge nq-b-' + td.tier }, td.tier));
					chainChildren.push(E('span', {}, lbl));
				});
				regBox.appendChild(E('div', { 'class': 'nq-group-item' }, [
					E('div', { 'class': 'nq-group-head' }, [
						E('span', {}, k),
						E('span', { 'class': 'nq-tag' }, mode)
					]),
					E('div', { 'class': 'nq-chain' }, chainChildren)
				]));
			});
		}

		if (aiKeys.length > 0 || regKeys.length > 0) {
			this.bodyEl.appendChild(E('div', { 'class': 'nq-two-col' }, [aiBox, regBox]));
		} else {
			this.bodyEl.appendChild(E('div', { 'class': 'nq-panel' }, [
				E('div', { 'class': 'nq-panel-title', 'style': 'margin-bottom:0;' }, [
					E('span', {}, '订阅「' + (cur.profile || this.state.activeProfile) + '」概览'),
					E('small', {}, '检测时间：' + (cur.updated_at || '-') + ' · 该订阅节点归属「其他」地区，仅展示下方纯净度明细')
				])
			]));
		}

		// 3. 明细表与多条件筛选
		var seenReg = {};
		var regionList = ['ALL'];
		(cur.summary || []).forEach(function(r) {
			if (r.region && !seenReg[r.region]) { seenReg[r.region] = true; regionList.push(r.region); }
		});

		var q = (this.state.searchText || '').trim().toLowerCase();
		var rows = (cur.summary || []).filter(function(r) {
			if (self.state.filterRegion !== 'ALL' && r.region !== self.state.filterRegion) return false;
			if (self.state.filterTier !== 'ALL' && r.tier !== self.state.filterTier) return false;
			if (self.state.filterRisk === 'clean' && r.risk !== 'clean') return false;
			if (self.state.filterRisk === 'flagged' && (r.risk === 'clean' || r.risk === '-')) return false;
			if (q) {
				var hay = [r.region, r.tier, r.name, r.ip, r.org, r.risk, r.type, r.source].join(' ').toLowerCase();
				if (hay.indexOf(q) < 0) return false;
			}
			return true;
		});

		this.sortRows(rows);

		var hasFilter = this.state.filterRegion !== 'ALL' || this.state.filterTier !== 'ALL' || this.state.filterRisk !== 'ALL' || !!q;

		var riskSel = E('select', {
			'class': 'nq-select',
			'change': function(ev) {
				self.state.filterRisk = ev.target.value;
				self.renderBody();
			}
		}, [
			E('option', { 'value': 'ALL', 'selected': this.state.filterRisk === 'ALL' ? 'selected' : null }, '全部风险'),
			E('option', { 'value': 'clean', 'selected': this.state.filterRisk === 'clean' ? 'selected' : null }, '仅纯净'),
			E('option', { 'value': 'flagged', 'selected': this.state.filterRisk === 'flagged' ? 'selected' : null }, '仅含风险标记')
		]);

		var searchInput = E('input', {
			'class': 'nq-input',
			'type': 'search',
			'placeholder': '搜索节点 / IP / 归属组织...',
			'value': this.state.searchText,
			'input': function(ev) {
				self.state.searchText = ev.target.value;
				self.renderTableBodyOnly(rows, cur);
			}
		});

		var resetBtn = hasFilter ? E('button', {
			'class': 'nq-btn',
			'click': function() {
				self.state.filterRegion = 'ALL';
				self.state.filterTier = 'ALL';
				self.state.filterRisk = 'ALL';
				self.state.searchText = '';
				self.renderBody();
			}
		}, '清除筛选') : E('span');

		var cols = [
			{ key: 'region', label: '地区' },
			{ key: 'composite_score', label: '综合分', defaultDesc: true },
			{ key: 'rank', label: '档位' },
			{ key: 'name', label: '节点名称' },
			{ key: 'speed_mbps', label: '实测速度', defaultDesc: true },
			{ key: 'response_ms', label: '网页响应' },
			{ key: 'delay', label: '常规延迟' },
			{ key: 'ai_delay', label: 'OpenAI 延迟' },
			{ key: 'type', label: 'IP 类型' },
			{ key: 'risk', label: '风险状态' },
			{ key: 'ip', label: '出口 IP' },
			{ key: 'org', label: '归属组织' },
			{ key: 'source', label: '来源' },
			{ key: '_action', label: '操作', sortable: false }
		];

		var thead = E('thead', {}, [
			E('tr', {}, cols.map(function(col) {
				if (col.sortable === false) {
					return E('th', { 'style': 'cursor:default;' }, col.label);
				}
				var arrow = self.state.sortKey === col.key ? (self.state.sortAsc ? ' ▲' : ' ▼') : '';
				return E('th', {
					'click': function() {
						if (self.state.sortKey === col.key) self.state.sortAsc = !self.state.sortAsc;
						else { self.state.sortKey = col.key; self.state.sortAsc = !col.defaultDesc; }
						self.renderBody();
					}
				}, col.label + arrow);
			}))
		]);

		this.tbodyEl = E('tbody');
		this.rowCountEl = E('small');
		this.fillTableRows(rows, (cur.summary || []).length);

		var tablePanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '全部节点质量与测速明细'),
				this.rowCountEl
			]),
			E('div', { 'class': 'nq-controls' }, [
				E('div', { 'class': 'nq-pills' }, regionList.map(function(rg) {
					return E('button', {
						'class': 'nq-pill' + (self.state.filterRegion === rg ? ' active' : ''),
						'click': function() {
							self.state.filterRegion = rg;
							self.renderBody();
						}
					}, rg === 'ALL' ? '全部地区' : rg);
				})),
				riskSel,
				searchInput,
				resetBtn
			]),
			E('div', { 'class': 'nq-table-box' }, [
				E('table', { 'class': 'nq-table' }, [thead, this.tbodyEl])
			])
		]);

		this.bodyEl.appendChild(tablePanel);
	},

	speedClass: function(mbps) {
		if (mbps == null) return '';
		var v = Number(mbps);
		var minTh = (this.state.config && this.state.config.speed_min_mbps) || 15;
		if (v >= 100) return 'nq-speed-fast';
		if (v < 5) return 'nq-speed-slow';
		if (v < minTh) return 'nq-speed-warn';
		return '';
	},

	sortRows: function(rows) {
		var self = this;
		function responseOrder(ms) {
			if (ms === null || ms === undefined) return 2;
			return ms === 0 ? 1 : 0;
		}
		rows.sort(function(a, b) {
			var k = self.state.sortKey;
			var va = a[k], vb = b[k];
			if (k === 'response_ms') {
				// Successful requests first in either direction, then failures, then untested rows.
				const ca = responseOrder(va);
				const cb = responseOrder(vb);
				if (ca !== cb) return ca - cb;
				if (ca === 0 && va !== vb) return self.state.sortAsc ? va - vb : vb - va;
				return (a.rank - b.rank) || String(a.name).localeCompare(String(b.name), 'zh-CN');
			}
			if (k === 'delay' || k === 'ai_delay' || k === 'rank') {
				va = (va == null ? 999999 : Number(va));
				vb = (vb == null ? 999999 : Number(vb));
				if (va !== vb) return self.state.sortAsc ? (va - vb) : (vb - va);
				return (a.rank - b.rank) || ((a.delay == null ? 999999 : a.delay) - (b.delay == null ? 999999 : b.delay));
			}
			if (k === 'composite_score' || k === 'speed_mbps') {
				var na = (va == null), nb = (vb == null);
				if (na !== nb) return na ? 1 : -1;
				if (!na && Number(va) !== Number(vb)) {
					return self.state.sortAsc ? (Number(va) - Number(vb)) : (Number(vb) - Number(va));
				}
				return (a.rank - b.rank) || ((a.delay == null ? 999999 : a.delay) - (b.delay == null ? 999999 : b.delay));
			}
			va = String(va == null ? '' : va);
			vb = String(vb == null ? '' : vb);
			var cmp = va.localeCompare(vb, 'zh-CN');
			return self.state.sortAsc ? cmp : -cmp;
		});
	},

	renderTableBodyOnly: function(_unused, cur) {
		var self = this;
		var q = (this.state.searchText || '').trim().toLowerCase();
		var rows = (cur.summary || []).filter(function(r) {
			if (self.state.filterRegion !== 'ALL' && r.region !== self.state.filterRegion) return false;
			if (self.state.filterTier !== 'ALL' && r.tier !== self.state.filterTier) return false;
			if (self.state.filterRisk === 'clean' && r.risk !== 'clean') return false;
			if (self.state.filterRisk === 'flagged' && (r.risk === 'clean' || r.risk === '-')) return false;
			if (q) {
				var hay = [r.region, r.tier, r.name, r.ip, r.org, r.risk, r.type, r.source].join(' ').toLowerCase();
				if (hay.indexOf(q) < 0) return false;
			}
			return true;
		});
		this.sortRows(rows);
		this.fillTableRows(rows, (cur.summary || []).length);
	},

	delayCell: function(ms, history, target) {
		let label = '-';
		if (ms !== null && ms !== undefined)
			label = ms === 0 ? '请求失败' : ms + ' ms';
		if (target === 'google') label = 'Google · ' + label;
		if (target === 'cloudflare') label = 'Cloudflare · ' + label;
		const cell = E('td', { 'class': 'nq-mono' }, label);
		if (history && history.samples > 0) {
			cell.appendChild(E('div', {}, '成功 ' + history.success_pct + '% · ' + history.samples + ' 次'));
			if (history.jitter_ms !== null && history.jitter_ms !== undefined)
				cell.appendChild(E('div', {}, '抖动 ' + history.jitter_ms + ' ms'));
			if (history.slow_pct > 0 || (target && history.slow_pct === 0))
				cell.appendChild(E('div', {}, '慢响应 ≥1 秒 · ' + history.slow_pct + '%'));
		}
		return cell;
	},

	fillTableRows: function(rows, totalLen) {
		var self = this;
		if (!this.tbodyEl) return;
		this.tbodyEl.innerHTML = '';
		if (this.rowCountEl) {
			this.rowCountEl.textContent = '显示 ' + rows.length + ' / ' + totalLen + ' 条';
		}
		if (rows.length === 0) {
			this.tbodyEl.appendChild(E('tr', {}, [
				E('td', { 'colspan': '14', 'class': 'nq-empty' }, '无匹配节点')
			]));
			return;
		}
		var st = this.state.status || {};
		var activeProf = (this.state.orders && this.state.orders.active_profile) || st.active_profile || '';
		var canSpeedtestRow = !!(st.clash_running && activeProf && this.state.activeProfile === activeProf);
		var isBusy = !!(
			(st.state && st.state.running) ||
			this.state.wasSpeedtesting ||
			(this.state.speedtest && this.state.speedtest.running) ||
			this.state.wasUpdating
		);

		rows.forEach(function(r) {
			var riskCls = r.risk === 'clean' ? 'nq-risk-clean' : (/(Abuser|Tor)/.test(r.risk) ? 'nq-risk-high' : (r.risk === '-' ? '' : 'nq-risk-warn'));
			var riskTxt = r.risk === 'clean' ? '纯净' : r.risk;
			var ipEl = r.ip ? E('span', {
				'class': 'nq-mono nq-copy-ip',
				'title': '点击复制出口 IP',
				'click': function(ev) {
					var target = ev.target;
					if (navigator.clipboard && navigator.clipboard.writeText) {
						navigator.clipboard.writeText(r.ip).then(function() {
							var orig = target.textContent;
							target.textContent = '已复制';
							setTimeout(function() { target.textContent = orig; }, 900);
						}).catch(function() {});
					}
				}
			}, r.ip) : E('span', { 'class': 'nq-mono' }, '-');

			var scoreTxt = r.composite_score != null ? Number(r.composite_score).toFixed(1) : '-';
			var spEl;
			if (r.speed_mbps != null) {
				var mbps = Number(r.speed_mbps);
				var tip = (mbps / 8).toFixed(1) + ' MB/s' + (r.speed_ttfb_ms != null ? (' · TTFB ' + r.speed_ttfb_ms + ' ms') : '');
				spEl = E('span', { 'class': 'nq-mono ' + self.speedClass(mbps), 'title': tip }, mbps.toFixed(1) + ' Mbps');
			} else {
				spEl = E('span', { 'class': 'nq-mono', 'style': 'color:var(--nq-muted)' }, '-');
			}

			var actionEl = canSpeedtestRow
				? E('button', {
					'class': 'nq-btn nq-btn-xs',
					'title': '经隔离槽单测该节点下载速度',
					'disabled': isBusy ? 'disabled' : null,
					'click': function() { self.triggerSpeedtest({ node: r.name }); }
				}, '测速')
				: E('span', { 'style': 'color:var(--nq-muted)', 'title': '仅当前生效订阅支持单节点实时测速' }, '-');

			this.tbodyEl.appendChild(E('tr', {}, [
				E('td', {}, r.region || '-'),
				E('td', { 'class': 'nq-mono nq-score-val' }, scoreTxt),
				E('td', {}, E('span', { 'class': 'nq-badge nq-b-' + r.tier }, r.tier)),
				E('td', {}, r.name || '-'),
				E('td', {}, spEl),
				self.delayCell(r.response_ms, r.web_stability, r.response_target),
				self.delayCell(r.delay, r.stability),
				self.delayCell(r.ai_delay, r.ai_stability),
				E('td', {}, TYPE_MAP[r.type] || r.type || '-'),
				E('td', { 'class': riskCls }, riskTxt),
				E('td', {}, ipEl),
				E('td', { 'class': 'nq-org' }, r.org || '-'),
				E('td', { 'class': 'nq-mono', 'style': 'color:var(--nq-muted)' }, r.source || '-'),
				E('td', {}, actionEl)
			]));
		}, this);
	},

	renderSettings: function() {
		var self = this;
		var c = this.state.config || {
			enabled: true, cron_enabled: true, cron_hour: 4, cron_minute: 30,
			cache_ttl_hours: 72, cache_prune_days: 7, max_cache_entries: 2000,
			delay_penalty_ms: 1500, region_strategy: 'weighted_fallback', ai_strategy: 'purity_balanced',
			region_delay_gap_ms: 50, region_delay_ratio_pct: 180,
			speedtest_enabled: true,
			speedtest_url: 'https://speed.cloudflare.com/__down?bytes=50000000',
			speedtest_top_k: 3, speedtest_threads: 2, speedtest_max_secs: 3, speedtest_max_mb: 25,
			speedtest_manual_threads: 4, speedtest_manual_secs: 5, speedtest_manual_mb: 200,
			speed_cache_ttl_hours: 24,
			weight_purity: 25, weight_delay: 35, weight_speed: 40,
			sticky_score_margin: 5, speed_min_mbps: 15,
			concurrency: 4, min_valid_percent: 50, auto_reload: true,
			cron_all_profiles: false,
			update_repo: 'haihaihailailo/openwrt-node-quality'
		};
		var curStrategy = c.region_strategy || 'weighted_fallback';
		var curAiStrategy = c.ai_strategy || 'purity_balanced';
		const responseTarget = c.response_target || 'google';
		var curGap = c.region_delay_gap_ms != null ? c.region_delay_gap_ms : 50;
		var curRatio = c.region_delay_ratio_pct != null ? c.region_delay_ratio_pct : 180;

		var refs = {};
		function numField(key, label, min, max, fallbackVal) {
			var val = c[key] != null ? c[key] : fallbackVal;
			var inp = E('input', { 'class': 'nq-input', 'type': 'number', 'min': String(min), 'max': String(max), 'value': String(val) });
			refs[key] = inp;
			return E('div', { 'class': 'nq-field' }, [
				E('label', {}, label),
				inp
			]);
		}
		function textField(key, label, placeholder, fallbackVal) {
			var val = (c[key] != null && c[key] !== '') ? c[key] : (fallbackVal || '');
			var inp = E('input', { 'class': 'nq-input', 'type': 'text', 'placeholder': placeholder || '', 'value': String(val) });
			refs[key] = inp;
			return E('div', { 'class': 'nq-field' }, [
				E('label', {}, label),
				inp
			]);
		}
		function checkField(key, label, onChange) {
			var attrs = { 'type': 'checkbox', 'checked': c[key] ? 'checked' : null };
			if (onChange) attrs.change = onChange;
			var inp = E('input', attrs);
			refs[key] = inp;
			return E('div', { 'class': 'nq-check-row' }, [
				inp,
				E('label', { 'style': 'margin:0;cursor:pointer;' }, label)
			]);
		}

		var regionNoteEl = E('div', { 'class': 'nq-strategy-note' }, '');
		var aiNoteEl = E('div', { 'class': 'nq-strategy-note' }, '');
		var presetHintEl = E('div', { 'class': 'nq-preset-hint' }, '点击上方场景预设可自动填入推荐策略与权重，核对或微调后点击底部「保存设置」生效。');

		function syncConditionalFields() {
			var regVal = refs.region_strategy ? refs.region_strategy.value : curStrategy;
			var aiVal = refs.ai_strategy ? refs.ai_strategy.value : curAiStrategy;
			var isBal = regVal === 'balanced';
			var needsSticky = regVal === 'weighted_fallback' || aiVal === 'weighted';
			if (refs.region_delay_gap_ms) refs.region_delay_gap_ms.disabled = !isBal;
			if (refs.region_delay_ratio_pct) refs.region_delay_ratio_pct.disabled = !isBal;
			if (refs.sticky_score_margin) refs.sticky_score_margin.disabled = !needsSticky;
			var spOn = refs.speedtest_enabled ? !!refs.speedtest_enabled.checked : true;
			if (refs.speedtest_top_k) refs.speedtest_top_k.disabled = !spOn;
			if (refs.speedtest_threads) refs.speedtest_threads.disabled = !spOn;
			if (refs.speedtest_max_secs) refs.speedtest_max_secs.disabled = !spOn;
			if (refs.speedtest_max_mb) refs.speedtest_max_mb.disabled = !spOn;
			regionNoteEl.textContent = REGION_STRATEGY_HINT[regVal] || '';
			aiNoteEl.textContent = AI_STRATEGY_HINT[aiVal] || '';
		}

		// 1. 普通地区自动组设置控件
		var strategySel = E('select', {
			'class': 'nq-select',
			'change': syncConditionalFields
		}, [
			E('option', { 'value': 'weighted_fallback', 'selected': curStrategy === 'weighted_fallback' ? 'selected' : null }, '综合评分固定顺位（推荐，含网页响应和稳定性）'),
			E('option', { 'value': 'latency_first', 'selected': curStrategy === 'latency_first' ? 'selected' : null }, '低延迟优先（原生 URL-Test 实时测延迟）'),
			E('option', { 'value': 'balanced', 'selected': curStrategy === 'balanced' ? 'selected' : null }, '均衡降档（纯净度优先，同区高延迟降档）'),
			E('option', { 'value': 'purity_first', 'selected': curStrategy === 'purity_first' ? 'selected' : null }, '严格纯净度优先（全地区按 8 档回退）')
		]);
		refs.region_strategy = strategySel;
		var strategyField = E('div', { 'class': 'nq-field' }, [
			E('label', {}, '普通地区自动组策略'),
			strategySel
		]);
		refs.response_target = E('select', { 'class': 'nq-select' }, [
			E('option', { 'value': 'google', 'selected': responseTarget === 'google' ? 'selected' : null }, 'Google'),
			E('option', { 'value': 'cloudflare', 'selected': responseTarget === 'cloudflare' ? 'selected' : null }, 'Cloudflare'),
			E('option', { 'value': 'off', 'selected': responseTarget === 'off' ? 'selected' : null }, '关闭')
		]);
		const responseField = E('div', { 'class': 'nq-field' }, [
			E('label', {}, '网页响应测试目标'),
			refs.response_target
		]);
		var stickyField = numField('sticky_score_margin', '冠军防震荡分差 (0-30)', 0, 30, 5);
		var gapField = numField('region_delay_gap_ms', '均衡降档延迟差值 (ms, 20-1000)', 20, 1000, curGap);
		var ratioField = numField('region_delay_ratio_pct', '均衡降档延迟倍率 (%, 110-500)', 110, 500, curRatio);

		// 2. AI 自动组设置控件
		var aiStrategySel = E('select', {
			'class': 'nq-select',
			'change': syncConditionalFields
		}, [
			E('option', { 'value': 'purity_balanced', 'selected': curAiStrategy === 'purity_balanced' ? 'selected' : null }, '纯净优先 · 低速安全让位（推荐，绝不降进脏 IP）'),
			E('option', { 'value': 'purity_strict', 'selected': curAiStrategy === 'purity_strict' ? 'selected' : null }, '严格纯净度优先（同档内比较速度和稳定性）'),
			E('option', { 'value': 'weighted', 'selected': curAiStrategy === 'weighted' ? 'selected' : null }, '综合评分（含 AI 稳定性和慢响应）')
		]);
		refs.ai_strategy = aiStrategySel;
		var aiStrategyField = E('div', { 'class': 'nq-field' }, [
			E('label', {}, 'AI 自动组策略'),
			aiStrategySel
		]);
		var minMbpsField = numField('speed_min_mbps', '低速让位 / 扣分阈值 (Mbps, 1-200)', 1, 200, 15);
		var delayPenField = numField('delay_penalty_ms', '超高延迟降档阈值 (ms, 200-10000)', 200, 10000, 1500);

		// 3. 下载测速与三维综合权重控件
		var spEnabledField = checkField('speedtest_enabled', '启用巡检决赛圈自动限流测速', syncConditionalFields);
		var spUrlField = textField('speedtest_url', '测速下载 URL（仅公网 http/https）', 'https://speed.cloudflare.com/__down?bytes=50000000', 'https://speed.cloudflare.com/__down?bytes=50000000');
		var spTopKField = numField('speedtest_top_k', '每地区决赛圈测速数量 Top-K (1-6)', 1, 6, 3);
		var spThreadsField = numField('speedtest_threads', '巡检测速并发连接数 (1-8)', 1, 8, 2);
		var spMaxSecsField = numField('speedtest_max_secs', '巡检单节点测速限时 (秒, 2-15)', 2, 15, 3);
		var spMaxMbField = numField('speedtest_max_mb', '巡检单节点流量上限 (MB, 2-200)', 2, 200, 25);
		var spManThreadsField = numField('speedtest_manual_threads', '手动测速并发连接数 (1-8)', 1, 8, 4);
		var spManSecsField = numField('speedtest_manual_secs', '手动测速限时 (秒, 2-15)', 2, 15, 5);
		var spManMbField = numField('speedtest_manual_mb', '手动测速流量上限 (MB, 5-1000)', 5, 1000, 200);
		var spTtlField = numField('speed_cache_ttl_hours', '速度缓存有效期 (小时, 1-168)', 1, 168, 24);
		var wPurityField = numField('weight_purity', '纯净度权重 (0-100)', 0, 100, 25);
		var wDelayField = numField('weight_delay', '延迟权重 (0-100)', 0, 100, 35);
		var wSpeedField = numField('weight_speed', '速度权重 (0-100)', 0, 100, 40);

		// 4. 一键场景预设
		var presets = [
			{
				label: '日常均衡（推荐）',
				desc: '普通区综合评分顺位 + AI 纯净优先低速安全让位（权重 25 / 35 / 40）',
				vals: { region_strategy: 'weighted_fallback', ai_strategy: 'purity_balanced', weight_purity: 25, weight_delay: 35, weight_speed: 40, speed_min_mbps: 15, sticky_score_margin: 5 }
			},
			{
				label: '极致速度',
				desc: '普通区与 AI 组均按综合分和稳定性排序（权重 15 / 35 / 50）',
				vals: { region_strategy: 'weighted_fallback', ai_strategy: 'weighted', weight_purity: 15, weight_delay: 35, weight_speed: 50, speed_min_mbps: 20, sticky_score_margin: 5 }
			},
			{
				label: '原生低延迟',
				desc: '普通区保持原生 URL-Test 实时低延迟 + AI 纯净优先低速让位',
				vals: { region_strategy: 'latency_first', ai_strategy: 'purity_balanced', weight_purity: 25, weight_delay: 35, weight_speed: 40, speed_min_mbps: 15, sticky_score_margin: 5 }
			},
			{
				label: '严格纯净',
				desc: '普通区与 AI 组均死守最高 8 档 IP 纯净度（权重 50 / 25 / 25）',
				vals: { region_strategy: 'purity_first', ai_strategy: 'purity_strict', weight_purity: 50, weight_delay: 25, weight_speed: 25, speed_min_mbps: 10, sticky_score_margin: 5 }
			}
		];

		var presetPanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '场景预设（一键填入，可继续微调）'),
				E('small', {}, '保存至 /etc/openclash/node-quality/config.json')
			]),
			E('div', { 'class': 'nq-preset-bar' }, presets.map(function(pr) {
				return E('button', {
					'class': 'nq-btn',
					'title': pr.desc,
					'click': function() {
						Object.keys(pr.vals).forEach(function(k) {
							if (refs[k]) refs[k].value = String(pr.vals[k]);
						});
						syncConditionalFields();
						presetHintEl.textContent = '已填入「' + pr.label + '」：' + pr.desc + '（请点击页面底部「保存设置」生效）';
					}
				}, pr.label);
			})),
			presetHintEl
		]);

		var normalPanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '普通地区自动组设置'),
				E('small', {}, '各地区的「-自动」组')
			]),
			E('div', { 'class': 'nq-form-grid' }, [
				strategyField,
				responseField,
				stickyField,
				gapField,
				ratioField
			]),
			regionNoteEl
		]);

		var aiPanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, 'AI 自动组设置'),
				E('small', {}, '各地区的「-AI-自动」组')
			]),
			E('div', { 'class': 'nq-form-grid' }, [
				aiStrategyField,
				minMbpsField,
				delayPenField
			]),
			aiNoteEl
		]);

		syncConditionalFields();

		var msgBox = E('div');
		var saveBtn = E('button', {
			'class': 'nq-btn nq-btn-primary',
			'click': function() {
				var prevStrat = (self.state.config && self.state.config.region_strategy) || curStrategy;
				var prevAiStrat = (self.state.config && self.state.config.ai_strategy) || curAiStrategy;
				const prevTarget = (self.state.config && self.state.config.response_target) || responseTarget;
				var payload = {
					enabled: !!refs.enabled.checked,
					cron_enabled: !!refs.cron_enabled.checked,
					cron_hour: parseInt(refs.cron_hour.value, 10),
					cron_minute: parseInt(refs.cron_minute.value, 10),
					cache_ttl_hours: parseInt(refs.cache_ttl_hours.value, 10),
					cache_prune_days: parseInt(refs.cache_prune_days.value, 10),
					max_cache_entries: parseInt(refs.max_cache_entries.value, 10),
					delay_penalty_ms: parseInt(refs.delay_penalty_ms.value, 10),
					region_strategy: String(refs.region_strategy.value || 'weighted_fallback'),
					ai_strategy: String(refs.ai_strategy.value || 'purity_balanced'),
					response_target: refs.response_target.value,
					region_delay_gap_ms: parseInt(refs.region_delay_gap_ms.value, 10),
					region_delay_ratio_pct: parseInt(refs.region_delay_ratio_pct.value, 10),
					speedtest_enabled: !!refs.speedtest_enabled.checked,
					speedtest_url: String(refs.speedtest_url.value || '').trim(),
					speedtest_top_k: parseInt(refs.speedtest_top_k.value, 10),
					speedtest_threads: parseInt(refs.speedtest_threads.value, 10),
					speedtest_max_secs: parseInt(refs.speedtest_max_secs.value, 10),
					speedtest_max_mb: parseInt(refs.speedtest_max_mb.value, 10),
					speedtest_manual_threads: parseInt(refs.speedtest_manual_threads.value, 10),
					speedtest_manual_secs: parseInt(refs.speedtest_manual_secs.value, 10),
					speedtest_manual_mb: parseInt(refs.speedtest_manual_mb.value, 10),
					speed_cache_ttl_hours: parseInt(refs.speed_cache_ttl_hours.value, 10),
					weight_purity: parseInt(refs.weight_purity.value, 10),
					weight_delay: parseInt(refs.weight_delay.value, 10),
					weight_speed: parseInt(refs.weight_speed.value, 10),
					sticky_score_margin: parseInt(refs.sticky_score_margin.value, 10),
					speed_min_mbps: parseInt(refs.speed_min_mbps.value, 10),
					concurrency: parseInt(refs.concurrency.value, 10),
					min_valid_percent: parseInt(refs.min_valid_percent.value, 10),
					auto_reload: !!refs.auto_reload.checked,
					cron_all_profiles: !!refs.cron_all_profiles.checked,
					update_repo: String(refs.update_repo.value || '').trim()
				};
				saveBtn.disabled = true;
				msgBox.innerHTML = '';
				callSetConfig(
					payload.enabled, payload.cron_enabled, payload.cron_hour, payload.cron_minute,
					payload.cache_ttl_hours, payload.cache_prune_days, payload.max_cache_entries,
					payload.delay_penalty_ms, payload.region_strategy, payload.ai_strategy, payload.region_delay_gap_ms, payload.region_delay_ratio_pct,
					payload.speedtest_enabled, payload.speedtest_url, payload.speedtest_top_k, payload.speedtest_threads,
					payload.speedtest_max_secs, payload.speedtest_max_mb, payload.speedtest_manual_threads, payload.speedtest_manual_secs, payload.speedtest_manual_mb,
					payload.speed_cache_ttl_hours, payload.weight_purity, payload.weight_delay, payload.weight_speed,
					payload.sticky_score_margin, payload.speed_min_mbps,
					payload.concurrency, payload.min_valid_percent, payload.auto_reload,
					payload.cron_all_profiles, payload.update_repo, payload.response_target
				).then(function(res) {
					saveBtn.disabled = false;
					if (res && res.ok) {
						self.state.config = res.config;
						const stratChanged = res.config && (
							res.config.region_strategy !== prevStrat ||
							res.config.ai_strategy !== prevAiStrat ||
							res.config.response_target !== prevTarget
						);
						var okText = stratChanged
							? '设置已保存并同步定时任务，下次巡检时使用新策略和测试目标'
							: '设置已保存并同步定时任务';
						msgBox.appendChild(E('div', { 'class': 'nq-banner nq-ok', 'style': 'margin-top:10px;margin-bottom:0;' }, okText));
						callStatus().then(function(st) {
							if (st && st.ok) { self.state.status = st; self.renderHeader(); }
						}).catch(function() {});
					} else {
						msgBox.appendChild(E('div', { 'class': 'nq-banner nq-err', 'style': 'margin-top:10px;margin-bottom:0;' }, '保存失败：' + ((res && res.error) || '参数无效')));
					}
				}).catch(function(err) {
					saveBtn.disabled = false;
					msgBox.appendChild(E('div', { 'class': 'nq-banner nq-err', 'style': 'margin-top:10px;margin-bottom:0;' }, '保存请求异常：' + String(err)));
				});
			}
		}, '保存设置');

		var speedPanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '下载测速与三维综合权重'),
				E('small', {}, '三项权重自动按比例归一化，用于普通区综合顺位与 AI 组优选')
			]),
			E('div', { 'class': 'nq-form-grid' }, [
				spEnabledField,
				spUrlField,
				spTopKField,
				spThreadsField,
				spMaxSecsField,
				spMaxMbField,
				spManThreadsField,
				spManSecsField,
				spManMbField,
				spTtlField,
				wPurityField,
				wDelayField,
				wSpeedField
			])
		]);

		var basePanel = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '基础运行、定时任务与在线更新'),
				E('small', {}, '零常驻进程，定时由系统 cron 触发')
			]),
			E('div', { 'class': 'nq-form-grid' }, [
				checkField('enabled', '启用节点质量动态优选'),
				checkField('cron_enabled', '启用每日定时检测'),
				checkField('auto_reload', '优选顺位变化时自动热重载 OpenClash，失败不重启'),
				checkField('cron_all_profiles', '每日定时检测全部订阅（非当前走隔离沙盒）'),
				numField('cron_hour', '定时小时 (0-23)', 0, 23, 4),
				numField('cron_minute', '定时分钟 (0-59)', 0, 59, 30),
				numField('concurrency', '并发探测路数 (1-8)', 1, 8, 4),
				numField('cache_ttl_hours', 'IP 缓存有效期 (小时, 1-720)', 1, 720, 72),
				numField('cache_prune_days', '缓存最长保留 (天, 1-30)', 1, 30, 7),
				numField('max_cache_entries', '缓存条目上限 (100-5000)', 100, 5000, 2000),
				numField('min_valid_percent', '最低有效质量率门槛 (%, 10-100)', 10, 100, 50),
				textField('update_repo', 'GitHub 更新仓库 (owner/repo)', 'haihaihailailo/openwrt-node-quality', 'haihaihailailo/openwrt-node-quality')
			]),
			E('div', { 'class': 'nq-actions' }, [saveBtn]),
			msgBox
		]);

		this.bodyEl.appendChild(presetPanel);
		this.bodyEl.appendChild(E('div', { 'class': 'nq-two-col' }, [normalPanel, aiPanel]));
		this.bodyEl.appendChild(speedPanel);
		this.bodyEl.appendChild(basePanel);
	},

	renderLog: function() {
		var self = this;
		var btnRefresh = E('button', {
			'class': 'nq-btn',
			'click': function() {
				callLog(150).then(function(lg) {
					if (lg && lg.ok) {
						self.state.logText = lg.content || '';
						self.renderBody();
					}
				}).catch(function() {});
			}
		}, '刷新日志');

		this.bodyEl.appendChild(E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '最近运行日志 (/tmp/node-quality.log)'),
				btnRefresh
			]),
			E('pre', { 'class': 'nq-log-pre' }, this.state.logText || '暂无日志记录')
		]));
	}
});
