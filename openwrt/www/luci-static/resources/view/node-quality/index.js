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
		'delay_penalty_ms', 'region_strategy', 'region_delay_gap_ms', 'region_delay_ratio_pct',
		'concurrency', 'min_valid_percent', 'auto_reload',
		'cron_all_profiles', 'update_repo'
	]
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
	delay: '并发测速',
	probe_ip: '探测出口 IP',
	query_quality: '6 源质量判定',
	scoring: '计算 8 档排序',
	reloading: '重载 OpenClash',
	error: '上次执行异常'
};
var REGION_STRATEGY_MAP = {
	latency_first: '低延迟优先',
	balanced: '均衡降档',
	purity_first: '严格纯净度'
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
			callLog(150).catch(function() { return { ok: true, content: '' }; })
		]);
	},

	render: function(results) {
		var self = this;
		this.state = {
			status: results[0] || {},
			orders: results[1] || { profiles: {} },
			config: (results[2] && results[2].config) || null,
			configError: (results[2] && results[2].error) || '',
			logText: (results[3] && results[3].content) || '',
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
				self.state.status = st;
				self.state.wasRunning = nowRunning;
				self.renderHeader();
				self.renderBanner();
				if (finishedJustNow || nowRunning) {
					callLog(150).then(function(lg) {
						if (lg && lg.ok) {
							self.state.logText = lg.content || '';
							if (self.state.activeTab === 'log') self.renderBody();
						}
					}).catch(function() {});
				}
				if (finishedJustNow) {
					callOrders().then(function(ord) {
						if (ord && ord.ok) {
							self.state.orders = ord;
							var plist2 = self.getProfileList();
							var stillExists = self.state.activeProfile && plist2.some(function(p) { return p.name === self.state.activeProfile; });
							if (!stillExists && plist2.length > 0) {
								var act2 = ord.active_profile || '';
								self.state.activeProfile = plist2.some(function(p) { return p.name === act2; }) ? act2 : plist2[0].name;
							}
							self.renderAll();
						}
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
			'地区策略：' + (REGION_STRATEGY_MAP[st.region_strategy] || '低延迟优先'),
			'内核：' + (st.clash_running ? ('运行中 (PID ' + st.clash_pid + ')') : '未运行'),
			'并发槽：' + (st.ready_slots || 0) + ' 路',
			'每日定时：' + (st.cron || '-'),
			'缓存 IP：' + (st.cache_entries || 0) + ' 条',
			'v' + (st.version || '1.0.0')
		];

		var isUpdating = !!(this.state.wasUpdating || (this.state.updateProgress && this.state.updateProgress.running));

		var runLabel = isRunning ? '检测中...' : (selectedIsSandbox ? '沙盒检测此订阅' : '检测此订阅');
		var btnRun = E('button', {
			'class': 'nq-btn nq-btn-primary',
			'title': selectedIsSandbox
				? ('在隔离沙盒中检测「' + selectedName + '」，不切换不重启 OpenClash')
				: ('检测订阅「' + (selectedName || st.active_profile || '当前') + '」'),
			'disabled': (isRunning || isUpdating) ? 'disabled' : null,
			'click': function() { self.triggerRun({ forceRefresh: false, profile: selectedName }); }
		}, runLabel);

		var btnForce = E('button', {
			'class': 'nq-btn',
			'title': '忽略 72 小时 IP 缓存，重新对当前所选订阅进行 6 源质量判定',
			'disabled': (isRunning || isUpdating) ? 'disabled' : null,
			'click': function() { self.triggerRun({ forceRefresh: true, profile: selectedName }); }
		}, '强制刷新');

		var actionBtns = [btnRun, btnForce];

		if (availCount > 1) {
			actionBtns.push(E('button', {
				'class': 'nq-btn',
				'title': '依次检测全部 ' + availCount + ' 份订阅，非当前订阅自动走隔离沙盒，不影响上网',
				'disabled': (isRunning || isUpdating) ? 'disabled' : null,
				'click': function() { self.triggerRun({ forceRefresh: false, allProfiles: true }); }
			}, '检测全部'));
		}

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

		var aiBox = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, 'AI 固定顺位组'),
				E('small', {}, 'Fallback 死守第 1 位，同档粘性防飘 IP')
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
					item.appendChild(E('div', { 'class': 'nq-ai-row' }, [
						E('span', { 'class': 'nq-rank-num' + (idx === 0 ? ' first' : '') }, String(idx + 1)),
						E('span', { 'class': 'nq-badge nq-b-' + tier }, tier),
						E('span', {}, nm),
						E('span', { 'class': 'nq-mono', 'style': 'color:var(--nq-muted)' }, dtxt)
					]));
				});
				aiBox.appendChild(item);
			});
		}

		var regOrder = ['新加坡-自动', '日本-自动', '美国-自动', '香港-自动', '台湾-自动', '越南-自动'];
		var regKeys = regOrder.filter(function(k) { return cur.regions && cur.regions[k]; });
		Object.keys(cur.regions || {}).forEach(function(k) { if (regKeys.indexOf(k) < 0) regKeys.push(k); });

		var docStrategy = cur.region_strategy || 'purity_first';
		var cfgStrategy = (this.state.config && this.state.config.region_strategy) || st.region_strategy || docStrategy;
		var regSubTitle = docStrategy === 'latency_first'
			? ('低延迟优先 · 仅左侧 AI 组锁定纯净度 · ' + (cur.updated_at || '-'))
			: (docStrategy === 'balanced'
				? ('均衡模式 · 高延迟自动降档 · ' + (cur.updated_at || '-'))
				: ('检测时间：' + (cur.updated_at || '-')));
		if (cfgStrategy !== docStrategy) {
			regSubTitle += ' · 已设为' + (REGION_STRATEGY_MAP[cfgStrategy] || cfgStrategy) + '，待下次检测生效';
		}

		var regBox = E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, docStrategy === 'latency_first' ? '地区自动组（低延迟优先）' : '地区自动分层'),
				E('small', {}, regSubTitle)
			])
		]);
		if (regKeys.length === 0) {
			regBox.appendChild(E('div', { 'class': 'nq-empty' }, '暂无地区分组数据'));
		} else {
			regKeys.forEach(function(k) {
				var tiers = cur.regions[k] || [];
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

		rows.sort(function(a, b) {
			var k = self.state.sortKey;
			var va = a[k], vb = b[k];
			if (k === 'delay' || k === 'ai_delay' || k === 'rank') {
				va = (va == null ? 999999 : Number(va));
				vb = (vb == null ? 999999 : Number(vb));
				if (va !== vb) return self.state.sortAsc ? (va - vb) : (vb - va);
				return (a.rank - b.rank) || ((a.delay == null ? 999999 : a.delay) - (b.delay == null ? 999999 : b.delay));
			}
			va = String(va == null ? '' : va);
			vb = String(vb == null ? '' : vb);
			var cmp = va.localeCompare(vb, 'zh-CN');
			return self.state.sortAsc ? cmp : -cmp;
		});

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
			{ key: 'rank', label: '档位' },
			{ key: 'name', label: '节点名称' },
			{ key: 'delay', label: '常规延迟' },
			{ key: 'ai_delay', label: 'OpenAI 延迟' },
			{ key: 'type', label: 'IP 类型' },
			{ key: 'risk', label: '风险状态' },
			{ key: 'ip', label: '出口 IP' },
			{ key: 'org', label: '归属组织' },
			{ key: 'source', label: '来源' }
		];

		var thead = E('thead', {}, [
			E('tr', {}, cols.map(function(col) {
				var arrow = self.state.sortKey === col.key ? (self.state.sortAsc ? ' ▲' : ' ▼') : '';
				return E('th', {
					'click': function() {
						if (self.state.sortKey === col.key) self.state.sortAsc = !self.state.sortAsc;
						else { self.state.sortKey = col.key; self.state.sortAsc = true; }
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
				E('span', {}, '全部节点纯净度明细'),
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
		rows.sort(function(a, b) {
			var k = self.state.sortKey;
			var va = a[k], vb = b[k];
			if (k === 'delay' || k === 'ai_delay' || k === 'rank') {
				va = (va == null ? 999999 : Number(va));
				vb = (vb == null ? 999999 : Number(vb));
				if (va !== vb) return self.state.sortAsc ? (va - vb) : (vb - va);
				return (a.rank - b.rank) || ((a.delay == null ? 999999 : a.delay) - (b.delay == null ? 999999 : b.delay));
			}
			va = String(va == null ? '' : va);
			vb = String(vb == null ? '' : vb);
			var cmp = va.localeCompare(vb, 'zh-CN');
			return self.state.sortAsc ? cmp : -cmp;
		});
		this.fillTableRows(rows, (cur.summary || []).length);
	},

	fillTableRows: function(rows, totalLen) {
		if (!this.tbodyEl) return;
		this.tbodyEl.innerHTML = '';
		if (this.rowCountEl) {
			this.rowCountEl.textContent = '显示 ' + rows.length + ' / ' + totalLen + ' 条';
		}
		if (rows.length === 0) {
			this.tbodyEl.appendChild(E('tr', {}, [
				E('td', { 'colspan': '10', 'class': 'nq-empty' }, '无匹配节点')
			]));
			return;
		}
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

			this.tbodyEl.appendChild(E('tr', {}, [
				E('td', {}, r.region || '-'),
				E('td', {}, E('span', { 'class': 'nq-badge nq-b-' + r.tier }, r.tier)),
				E('td', {}, r.name || '-'),
				E('td', { 'class': 'nq-mono' }, r.delay != null ? (r.delay + ' ms') : '-'),
				E('td', { 'class': 'nq-mono' }, r.ai_delay != null ? (r.ai_delay + ' ms') : '-'),
				E('td', {}, TYPE_MAP[r.type] || r.type || '-'),
				E('td', { 'class': riskCls }, riskTxt),
				E('td', {}, ipEl),
				E('td', { 'class': 'nq-org' }, r.org || '-'),
				E('td', { 'class': 'nq-mono', 'style': 'color:var(--nq-muted)' }, r.source || '-')
			]));
		}, this);
	},

	renderSettings: function() {
		var self = this;
		var c = this.state.config || {
			enabled: true, cron_enabled: true, cron_hour: 4, cron_minute: 30,
			cache_ttl_hours: 72, cache_prune_days: 7, max_cache_entries: 2000,
			delay_penalty_ms: 1500, region_strategy: 'latency_first',
			region_delay_gap_ms: 50, region_delay_ratio_pct: 180,
			concurrency: 4, min_valid_percent: 50, auto_reload: true,
			cron_all_profiles: false,
			update_repo: 'haihaihailailo/openwrt-node-quality'
		};
		var curStrategy = c.region_strategy || 'latency_first';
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
		function textField(key, label, placeholder) {
			var inp = E('input', { 'class': 'nq-input', 'type': 'text', 'placeholder': placeholder || '', 'value': String(c[key] || '') });
			refs[key] = inp;
			return E('div', { 'class': 'nq-field' }, [
				E('label', {}, label),
				inp
			]);
		}
		function checkField(key, label) {
			var inp = E('input', { 'type': 'checkbox', 'checked': c[key] ? 'checked' : null });
			refs[key] = inp;
			return E('div', { 'class': 'nq-check-row' }, [
				inp,
				E('label', { 'style': 'margin:0;cursor:pointer;' }, label)
			]);
		}

		function syncBalancedFields() {
			var isBal = refs.region_strategy && refs.region_strategy.value === 'balanced';
			if (refs.region_delay_gap_ms) refs.region_delay_gap_ms.disabled = !isBal;
			if (refs.region_delay_ratio_pct) refs.region_delay_ratio_pct.disabled = !isBal;
		}

		var strategySel = E('select', {
			'class': 'nq-select',
			'change': syncBalancedFields
		}, [
			E('option', { 'value': 'latency_first', 'selected': curStrategy === 'latency_first' ? 'selected' : null }, '低延迟优先（推荐，仅 AI 组锁定纯净度）'),
			E('option', { 'value': 'balanced', 'selected': curStrategy === 'balanced' ? 'selected' : null }, '均衡（纯净度优先，同区高延迟自动降档）'),
			E('option', { 'value': 'purity_first', 'selected': curStrategy === 'purity_first' ? 'selected' : null }, '严格纯净度优先（全地区按 8 档回退）')
		]);
		refs.region_strategy = strategySel;
		var strategyField = E('div', { 'class': 'nq-field' }, [
			E('label', {}, '普通地区自动组策略'),
			strategySel
		]);

		var gapField = numField('region_delay_gap_ms', '均衡降档延迟差值 (ms, 20-1000)', 20, 1000, curGap);
		var ratioField = numField('region_delay_ratio_pct', '均衡降档延迟倍率 (%, 110-500)', 110, 500, curRatio);
		syncBalancedFields();

		var msgBox = E('div');
		var saveBtn = E('button', {
			'class': 'nq-btn nq-btn-primary',
			'click': function() {
				var prevStrat = (self.state.config && self.state.config.region_strategy) || curStrategy;
				var payload = {
					enabled: !!refs.enabled.checked,
					cron_enabled: !!refs.cron_enabled.checked,
					cron_hour: parseInt(refs.cron_hour.value, 10),
					cron_minute: parseInt(refs.cron_minute.value, 10),
					cache_ttl_hours: parseInt(refs.cache_ttl_hours.value, 10),
					cache_prune_days: parseInt(refs.cache_prune_days.value, 10),
					max_cache_entries: parseInt(refs.max_cache_entries.value, 10),
					delay_penalty_ms: parseInt(refs.delay_penalty_ms.value, 10),
					region_strategy: String(refs.region_strategy.value || 'latency_first'),
					region_delay_gap_ms: parseInt(refs.region_delay_gap_ms.value, 10),
					region_delay_ratio_pct: parseInt(refs.region_delay_ratio_pct.value, 10),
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
					payload.delay_penalty_ms, payload.region_strategy, payload.region_delay_gap_ms, payload.region_delay_ratio_pct,
					payload.concurrency, payload.min_valid_percent, payload.auto_reload,
					payload.cron_all_profiles, payload.update_repo
				).then(function(res) {
					saveBtn.disabled = false;
					if (res && res.ok) {
						self.state.config = res.config;
						var stratChanged = res.config && res.config.region_strategy !== prevStrat;
						var okText = stratChanged
							? '设置已保存并同步定时任务（地区策略变更将在下次检测或重载 OpenClash 后生效）'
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

		this.bodyEl.appendChild(E('div', { 'class': 'nq-panel' }, [
			E('div', { 'class': 'nq-panel-title' }, [
				E('span', {}, '运行与定时参数'),
				E('small', {}, '保存至 /etc/openclash/node-quality/config.json')
			]),
			E('div', { 'class': 'nq-form-grid' }, [
				checkField('enabled', '启用节点质量动态优选'),
				checkField('cron_enabled', '启用每日定时检测'),
				checkField('auto_reload', '排序变更时自动重载 OpenClash'),
				checkField('cron_all_profiles', '每日定时检测全部订阅（非当前走隔离沙盒）'),
				strategyField,
				gapField,
				ratioField,
				numField('cron_hour', '定时小时 (0-23)', 0, 23, 4),
				numField('cron_minute', '定时分钟 (0-59)', 0, 59, 30),
				numField('concurrency', '并发探测路数 (1-8)', 1, 8, 4),
				numField('cache_ttl_hours', 'IP 缓存有效期 (小时, 1-720)', 1, 720, 72),
				numField('cache_prune_days', '缓存最长保留 (天, 1-30)', 1, 30, 7),
				numField('max_cache_entries', '缓存条目上限 (100-5000)', 100, 5000, 2000),
				numField('delay_penalty_ms', '高延迟降档阈值 (ms, 200-10000)', 200, 10000, 1500),
				numField('min_valid_percent', '最低有效质量率门槛 (%, 10-100)', 10, 100, 50),
				textField('update_repo', 'GitHub 更新仓库 (owner/repo)', 'haihaihailailo/openwrt-node-quality')
			]),
			E('div', { 'class': 'nq-actions' }, [saveBtn]),
			msgBox
		]));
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
