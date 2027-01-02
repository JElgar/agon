import * as pulumi from "@pulumi/pulumi";
import * as command from '@pulumi/command';
import * as k8s from "@pulumi/kubernetes";
import * as cloudflare from "@pulumi/cloudflare";
import * as nginx from "@pulumi/kubernetes-ingress-nginx";
import * as aws from "@pulumi/aws";
import * as gcp from "@pulumi/gcp";
import * as tls from "@pulumi/tls";
import * as random from "@pulumi/random";

const config = new pulumi.Config();
const subdomainPrefix = pulumi.getStack();
// `prod` owns the bare domain; every other stack (staging, dev, ...) gets its
// own `<stack>.get-agon.com` subdomain, so they can never collide with it.
const baseDomain = subdomainPrefix === "prod" ? "get-agon.com" : `${subdomainPrefix}.get-agon.com`;
// The hostname the UI/API are served on: the stack's bare base domain
// (`get-agon.com` for prod, `staging.get-agon.com` for staging, ...).
const uiHostname = baseDomain;
// The UI's public URL — same host as `fullDomain` further down (kept as a
// separate constant: that one's a bare hostname for the Ingress `host`
// field, this is a full URL the worker uses to build push-notification deep
// links, needed up here since it's declared well before `fullDomain` is).
const agonUiUrl = `https://${uiHostname}`;

// pulumi config set --secret privateKeyBase64 "$(cat ~/.ssh/pulumi_agon_key | base64)"
const privateKeyBase64 = config.requireSecret("privateKeyBase64");
const privateKey = privateKeyBase64.apply(key => Buffer.from(key, 'base64').toString('utf8'));

// ── OVH VPS (replaces the old Hetzner cpx22) ─────────────────────────────────
// The VPS is provisioned and SSH-keyed OUT OF BAND (via the OVH control panel),
// not by Pulumi: the @ovhcloud/pulumi-ovh provider (v2.15.0) can't read a VPS
// back into state after ordering ("Could not find required property
// 'display_name'"), and its import path is equally broken. Since the VPS is a
// one-time monthly order we never want Pulumi to touch again (a re-order =
// another month's charge), managing it here bought only downside.
//
// MANUAL PREREQUISITES per stack (before `pulumi up`):
//   1. Order the VPS in the OVH panel.
//   2. Reinstall it with Ubuntu 26.04 and inject the public key matching the
//      `privateKeyBase64` stack secret (i.e. ~/.ssh/pulumi_agon_key.pub — paste
//      it in the panel's reinstall dialog), so `ssh root@<ip>` works.
//   3. Pin the node in config:
//        pulumi config set nodeIp <ipv4>
//        pulumi config set nodeServiceName <vpsXXXX.vps.ovh.net>
// staging VPS: vps-2027-model3, 6 vCPU / 12GB / 100GB NVMe, ~£11.13/mo.
// Teardown is a manual cancel in the OVH panel (deliberately not automated).
const nodeIpv4 = config.require("nodeIp");
const nodeServiceName = config.require("nodeServiceName");

const cloudflareZoneId = '3d1b2636aa31acc40c4044830fe4982c';

const dnsRecord = new cloudflare.DnsRecord('record', {
	zoneId: cloudflareZoneId,
	name: `*.${baseDomain}`,
	type: 'A',
	content: nodeIpv4,
	ttl: 300,
	proxied: false,
});

// A DNS wildcard (`*.<base>`) never covers the zone's own apex, and the UI/API
// are served at the bare base domain, so it needs its own record alongside the
// wildcard above (which still covers grafana., temporal.).
const apexDnsRecord = new cloudflare.DnsRecord('record-apex', {
	zoneId: cloudflareZoneId,
	name: baseDomain,
	type: 'A',
	content: nodeIpv4,
	ttl: 300,
	proxied: false,
});

const connection = {
	host: nodeIpv4,
	user: 'root',
	privateKey,
};

// Pin the version per stack with `pulumi config set k3sVersion v1.xx.y+k3s1`.
// Without it the installer follows the `stable` channel. The version is part
// of the command string, so changing it re-runs the (idempotent) installer,
// which upgrades k3s in place, restarts it and waits for the node to be Ready
// before anything that talks to the cluster API runs.
const k3sVersion = config.get('k3sVersion');
const k3sInstallEnv = k3sVersion
	? `INSTALL_K3S_VERSION=${k3sVersion}`
	: 'INSTALL_K3S_CHANNEL=stable';

// Newer Ubuntu kernels restrict unprivileged processes from running
// unconfined, which makes AppArmor deny signals between processes inside
// containers under containerd's default profile (nginx reloads, Postgres'
// end-of-recovery checkpoint). Turn that restriction off and persist it across
// reboots. Skipped on kernels that don't have the knob. Idempotent.
const apparmorSysctl = new command.remote.Command('apparmor-unconfined-sysctl', {
	connection,
	create: [
		'if [ -e /proc/sys/kernel/apparmor_restrict_unprivileged_unconfined ]; then',
		'sysctl -w kernel.apparmor_restrict_unprivileged_unconfined=0',
		"&& echo 'kernel.apparmor_restrict_unprivileged_unconfined=0' > /etc/sysctl.d/99-apparmor-containers.conf;",
		'fi',
	].join(' '),
})

const installK3s = new command.remote.Command('install-k3s', {
	connection,
	create: [
		`curl -sfL https://get.k3s.io | ${k3sInstallEnv} sh -s - --disable=traefik`,
		'for i in $(seq 1 60); do k3s kubectl wait --for=condition=Ready node --all --timeout=5s && exit 0; sleep 5; done; exit 1',
	].join(' && '),
}, { dependsOn: [apparmorSysctl] })

// OpenSearch refuses to start unless the host allows enough memory-mapped
// areas. Set it now and persist it across reboots. Idempotent.
const opensearchSysctl = new command.remote.Command('opensearch-vm-max-map-count', {
	connection,
	create: "sysctl -w vm.max_map_count=262144 && echo 'vm.max_map_count=262144' > /etc/sysctl.d/99-opensearch.conf",
}, { dependsOn: [installK3s] })

const getKubeconfig = new command.remote.Command('get-kubeconfig', {
	connection,
	create: 'cat /etc/rancher/k3s/k3s.yaml',
}, { dependsOn: [installK3s] })

const kubeconfig = pulumi.all([getKubeconfig.stdout, nodeIpv4]).apply(([kubeconfig, serverIp]) => {
	return kubeconfig.replace('127.0.0.1', serverIp)
});

const k8sProvider = new k8s.Provider('k3s-provider', {
	kubeconfig,
})

const cloudnativePgNamespace = new k8s.core.v1.Namespace("cloudnative-pg-namespace", {
	metadata: {
		name: "cnpg-system",
	}
}, { provider: k8sProvider });

const cloudnativePg = new k8s.helm.v4.Chart('cloudnative-pg', {
	chart: 'cloudnative-pg',
	version: 'v0.24.0',
	repositoryOpts: {
		repo: 'https://cloudnative-pg.github.io/charts'
	},
	namespace: cloudnativePgNamespace.metadata.apply(metadata => metadata.name),
}, { provider: k8sProvider })

const ctrl = new nginx.IngressController("nginx-ingress", {
	controller: {
		publishService: {
			enabled: true,
		},
		// Compress responses at the edge. Nothing behind the ingress does
		// (agon_service has no compression middleware, the UI's nginx has no
		// `gzip on`), and ingress-nginx defaults both of these to off, so
		// API JSON and the multi-MB JS bundles went out uncompressed. Brotli
		// wins for clients that accept it; gzip covers the rest. The default
		// gzip-types already include application/json and
		// application/javascript.
		config: {
			"use-gzip": "true",
			"enable-brotli": "true",
		},
	},
}, { provider: k8sProvider });

const certManagerNamespace = new k8s.core.v1.Namespace("cert-manager-namespace", {
	metadata: {
		name: "cert-manager",
	}
}, { provider: k8sProvider });

const certManager = new k8s.helm.v4.Chart('cert-manager', {
	chart: 'cert-manager',
	version: 'v1.17.2',
	repositoryOpts: {
		repo: 'https://charts.jetstack.io'
	},
	namespace: certManagerNamespace.metadata.apply(metadata => metadata.name),
	values: {
		crds: {
			enabled: true,
		}
	}
}, { provider: k8sProvider })

const issuer = new k8s.apiextensions.CustomResource('letsencrypt-prod', {
	apiVersion: 'cert-manager.io/v1',
	kind: 'ClusterIssuer',
	metadata: {
		name: 'letsencrypt-production',
		namespace: 'default',
	},
	spec: {
		acme: {
			email: config.get('letsencrypt-email'),
			server: 'https://acme-v02.api.letsencrypt.org/directory',
			privateKeySecretRef: {
				name: 'letsencrypt-production'
			},
			solvers: [
				{
					http01: {
						ingress: {
							class: 'nginx',
						}
					}
				}
			]
		}
	},
}, { provider: k8sProvider, dependsOn: [certManager, ctrl] })

// https://github.com/temporalio/helm-charts#install-with-your-own-postgresql
// helm install \
//   --repo https://go.temporal.io/helm-charts \
//   -f values/values.postgresql.yaml \
//   --set elasticsearch.enabled=false \
//   --set server.config.persistence.default.sql.user=postgresql_user \
//   --set server.config.persistence.default.sql.password=postgresql_password \
//   --set server.config.persistence.visibility.sql.user=postgresql_user \
//   --set server.config.persistence.visibility.sql.password=postgresql_password \
//   --set server.config.persistence.default.sql.host=postgresql_host \
//   --set server.config.persistence.visibility.sql.host=postgresql_host \
//   temporaltest temporal --timeout 900s

const temporalDb = new k8s.apiextensions.CustomResource("temporal-db", {
	apiVersion: "postgresql.cnpg.io/v1",
	kind: "Cluster",
	metadata: {
		name: "temporal",
	},
	spec: {
		instances: 1,
		storage: {
			size: "1Gi",
		},
		monitoring: {
			enablePodMonitor: true,
		},
	},
}, { provider: k8sProvider, dependsOn: [cloudnativePg] });

const temporalVisibilityDb = new k8s.apiextensions.CustomResource("temporal-visibility-db", {
	apiVersion: "postgresql.cnpg.io/v1",
	kind: "Cluster",
	metadata: {
		name: "temporal-visibility",
	},
	spec: {
		instances: 1,
		storage: {
			size: "1Gi",
		},
		monitoring: {
			enablePodMonitor: true,
		},
	},
}, { provider: k8sProvider, dependsOn: [cloudnativePg] });

const temporalDbSecretName = temporalDb.metadata.name.apply(value => `${value}-app`)
const temporalVisibilityDbSecretName = temporalVisibilityDb.metadata.name.apply(value => `${value}-app`)
// 
// const temporalDatabaseSecretData = k8s.core.v1.Secret.get(
// 	'temporal-db-secret', temporalDbSecretName.apply(value => `default/${value}`),
// 	{ dependsOn: [temporalDb], provider: k8sProvider }
// ).data
// 
// const temporalVisibilityDatabaseSecretData = k8s.core.v1.Secret.get(
// 	'temporal-visibility-db-secret', temporalVisibilityDbSecretName.apply(value => `default/${value}`),
// 	{ dependsOn: [temporalVisibilityDb], provider: k8sProvider }
// ).data

// const temporalDatabaseConnectionDetails = pulumi.all([temporalDbSecretName, temporalDatabaseSecretData]).apply(([name, data]) => {
// 	return {
// 		host: data['hostname'],
// 		user: data['username'],
// 		existingSecret: name,
// 		database: data['dbname'],
// 	};
// })
// 
// const temporalVisibilityConnectionDetails = pulumi.all([temporalVisibilityDbSecretName, temporalVisibilityDatabaseSecretData]).apply(([name, data]) => {
// 	return {
// 		host: data['hostname'],
// 		user: data['username'],
// 		existingSecret: name,
// 		database: data['dbname'],
// 	};
// })

const temporalDbConnectionConfig = {
	maxConns: 20,
	maxIdleConns: 20,
	maxConnLifetime: "1h",
	driver: 'postgres12',
};

const dbConnectionDetails = {
	host: "temporal-rw",
	port: 5432,
	database: "app",
	user: "app",
	existingSecret: "temporal-app",
}

const visibilityDbConnectionDetails = {
	host: "temporal-visibility-rw",
	port: 5432,
	database: "app",
	user: "app",
	existingSecret: "temporal-visibility-app",
}

// const temporalHelmValues = pulumi.all([temporalDatabaseConnectionDetails, temporalVisibilityConnectionDetails]).apply(([dbConnectionDetails, visibilityDbConnectionDetails]) => {
const temporalHelmValues = {
	server: {
		config: {
			persistence: {
				default: {
					driver: "sql",
					sql: {
						...temporalDbConnectionConfig,
						...dbConnectionDetails,
					},
				},
				visibility: {
					driver: "sql",
					sql: {
						...temporalDbConnectionConfig,
						...visibilityDbConnectionDetails,
					},
				},
			},
		}
	},
	schema: {
		createDatabase: {
			enabled: false,
		},
		setup: {
			enabled: true,
		},
		update: {
			enabled: true,
		},
	},
	postgresql: {
		enabled: true,
	},
	elasticsearch: {
		enabled: false,
	},
	mysql: {
		enabled: false,
	},
	prometheus: {
		enabled: false,
	},
	grafana: {
		enabled: false,
	},
	cassandra: {
		enabled: false,
	},
};

const temporal = new k8s.helm.v4.Chart('temporal', {
	chart: 'temporal',
	version: 'v0.63.0',
	repositoryOpts: {
		repo: 'https://go.temporal.io/helm-charts'
	},
	values: temporalHelmValues,
}, { provider: k8sProvider })

// Register the `default` Temporal namespace. The Helm chart's schema Jobs create
// the DB *schema* but NOT any namespace, so a fresh cluster has none — the UI's
// /namespaces/default/workflows 404s and the worker's task-queue poll has nowhere
// to land. This makes that registration declarative (survives teardown/rebuild)
// instead of a manual `tctl`/`temporal` step.
//
// Runs over the same SSH connection used to install k3s: k3s ships a working
// kubectl + kubeconfig on the node. We `kubectl exec` into the chart's
// admintools pod and create the namespace via its bundled `temporal` CLI.
// Idempotent: `namespace create` errors if it already exists, so we swallow a
// non-zero exit with `|| true` and let the wait-for-rollout be the real gate.
const registerTemporalNamespace = new command.remote.Command("register-temporal-namespace", {
	connection,
	create: [
		// Wait for the frontend to be reachable before registering (the namespace
		// API is served by the frontend, which depends on history/matching).
		"kubectl rollout status deploy/temporal-frontend --timeout=600s",
		// Create `default` with the same 72h retention the rest of the stack uses.
		"kubectl exec deploy/temporal-admintools -- temporal operator namespace create" +
			" --namespace default --address temporal-frontend:7233 --retention 72h || true",
	].join(" && "),
	// Re-run if the connection or command text changes.
	triggers: [nodeIpv4],
}, { dependsOn: [temporal] });

// ───────────────────────────────────────────────────────────────────────────
// AWS: DynamoDB single-table + least-privilege app credentials
// See docs/dynamodb-design.md. All entities live in one table addressed by
// PK/SK, with three overloaded GSIs. Streams are enabled to feed the async
// pipeline (EventBridge Pipe → SQS → worker; see docs/async-design.md).
// ───────────────────────────────────────────────────────────────────────────

// AWS credentials + region are read from the `aws:` config namespace by the
// default provider, exactly like cloudflare:apiToken / ovh:applicationKey. Set them
// as stack secrets (see the commented commands at the top of this file group):
//   pulumi config set aws:region eu-west-1
//   pulumi config set --secret aws:accessKey <id>
//   pulumi config set --secret aws:secretKey <secret>
// The region is also needed as a plain value for the app's env below.
const awsRegion = new pulumi.Config("aws").require("region");

const dynamoTable = new aws.dynamodb.Table("agon", {
	name: `agon-${pulumi.getStack()}`,
	billingMode: "PAY_PER_REQUEST",
	hashKey: "PK",
	rangeKey: "SK",
	// Only key/index attributes are declared; all others are schemaless.
	attributes: [
		{ name: "PK", type: "S" },
		{ name: "SK", type: "S" },
		{ name: "GSI1PK", type: "S" },
		{ name: "GSI1SK", type: "S" },
		{ name: "GSI2PK", type: "S" },
		{ name: "GSI2SK", type: "S" },
		{ name: "GSI3PK", type: "S" },
		{ name: "GSI3SK", type: "S" },
		{ name: "GSI4PK", type: "S" },
		{ name: "GSI4SK", type: "S" },
	],
	globalSecondaryIndexes: [
		{ name: "GSI1", hashKey: "GSI1PK", rangeKey: "GSI1SK", projectionType: "ALL" },
		{ name: "GSI2", hashKey: "GSI2PK", rangeKey: "GSI2SK", projectionType: "ALL" },
		{ name: "GSI3", hashKey: "GSI3PK", rangeKey: "GSI3SK", projectionType: "ALL" },
		// Entity index: every match / user / team / tournament, newest first by
		// type (`ENTITY#<type>` / `<created_at>#<id>`). KEYS_ONLY on purpose:
		// DynamoDB only writes to it when an item is created, deleted or has
		// its keys changed, so likes, comments and edits never cost an index
		// write. Readers get ids and fetch items themselves.
		// See agon_core/src/dao/entity_index.rs.
		{ name: "GSI4", hashKey: "GSI4PK", rangeKey: "GSI4SK", projectionType: "KEYS_ONLY" },
	],
	// Streams feed the async fan-out / search-indexing pipeline.
	streamEnabled: true,
	streamViewType: "NEW_AND_OLD_IMAGES",
	// Optional auto-expiry for ephemeral items (e.g. pending assets); items opt
	// in by setting a numeric `ttl` attribute (epoch seconds).
	ttl: { attributeName: "ttl", enabled: true },
	pointInTimeRecovery: { enabled: true },
});

// Least-privilege IAM user for the API/worker: CRUD on the table + query on its
// indexes + read the stream. No table-management or account-wide permissions.
const appAwsUser = new aws.iam.User("agon-app", {
	name: `agon-app-${pulumi.getStack()}`,
});

new aws.iam.UserPolicy("agon-app-dynamodb", {
	user: appAwsUser.name,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [
			{
				Sid: "TableCrud",
				Effect: "Allow",
				Action: [
					"dynamodb:GetItem",
					"dynamodb:BatchGetItem",
					"dynamodb:PutItem",
					// Used by the feed fan-out worker (write_feed_items -> BatchWriteItem);
					// without it the FanOutMatch workflow's write_feed_chunk activity
					// fails AccessDenied and retries forever.
					"dynamodb:BatchWriteItem",
					"dynamodb:UpdateItem",
					"dynamodb:DeleteItem",
					"dynamodb:Query",
					"dynamodb:TransactWriteItems",
					"dynamodb:TransactGetItems",
					"dynamodb:ConditionCheckItem",
				],
				// Table and all its indexes.
				Resource: [dynamoTable.arn, pulumi.interpolate`${dynamoTable.arn}/index/*`],
			},
			{
				Sid: "ReadStream",
				Effect: "Allow",
				Action: [
					"dynamodb:GetRecords",
					"dynamodb:GetShardIterator",
					"dynamodb:DescribeStream",
					"dynamodb:ListStreams",
				],
				Resource: [pulumi.interpolate`${dynamoTable.arn}/stream/*`],
			},
		],
	}),
});

// ── S3: asset storage ───────────────────────────────────────────────────────
// Private bucket for user-uploaded images (profile / team / match). The app
// hands clients presigned PUT URLs to upload and presigned GET URLs to read, so
// the bucket stays private and the API mediates all access. Provider-agnostic
// by design (see the Asset API) — swappable for R2/MinIO later without app
// changes.
const assetsBucket = new aws.s3.BucketV2("agon-assets", {
	bucket: `agon-assets-${pulumi.getStack()}`,
});

// Lock down public access; objects are only reachable via presigned URLs.
new aws.s3.BucketPublicAccessBlock("agon-assets", {
	bucket: assetsBucket.id,
	blockPublicAcls: true,
	blockPublicPolicy: true,
	ignorePublicAcls: true,
	restrictPublicBuckets: true,
});

// CORS: browsers upload the bytes directly to S3 via the presigned PUT, which is
// a cross-origin request from the app. Without this the preflight/PUT is blocked
// with "Access-Control-Allow-Origin missing". Mirrors the service's own CORS
// allowlist (local Vite + the get-agon.com apps). Reads aren't listed because
// objects are served through CloudFront, not the S3 origin, and only GET/PUT are
// used. `ExposeHeaders: ETag` lets the client read the upload response.
new aws.s3.BucketCorsConfigurationV2("agon-assets", {
	bucket: assetsBucket.id,
	corsRules: [
		{
			allowedMethods: ["PUT", "GET", "HEAD"],
			// The `*.get-agon.com` wildcard only matches a subdomain, not the bare
			// apex `prod` serves the UI from, so that one's listed explicitly too.
			allowedOrigins: ["http://localhost:5173", "https://*.get-agon.com", "https://get-agon.com"],
			allowedHeaders: ["*"],
			exposeHeaders: ["ETag"],
			maxAgeSeconds: 3000,
		},
	],
});

// Emit S3 events to EventBridge; the asset pipeline (S3 → EventBridge → SQS →
// worker) uses "object created" to flip a Pending asset to Uploaded and record
// its serving URL. The EventBridge rule + queue are defined further below.
new aws.s3.BucketNotification("agon-assets", {
	bucket: assetsBucket.id,
	eventbridge: true,
});

// Expire incomplete multipart uploads so abandoned uploads don't linger.
new aws.s3.BucketLifecycleConfigurationV2("agon-assets", {
	bucket: assetsBucket.id,
	rules: [
		{
			id: "abort-incomplete-uploads",
			status: "Enabled",
			abortIncompleteMultipartUpload: { daysAfterInitiation: 7 },
		},
	],
});

new aws.iam.UserPolicy("agon-app-s3", {
	user: appAwsUser.name,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [
			{
				Sid: "AssetObjectRw",
				Effect: "Allow",
				Action: ["s3:PutObject", "s3:GetObject"],
				Resource: [pulumi.interpolate`${assetsBucket.arn}/*`],
			},
		],
	}),
});

// ── CloudFront: private asset delivery ──────────────────────────────────────
// The assets bucket stays fully private (public access blocked above). The ONLY
// reader is this CloudFront distribution, granted via an Origin Access Control
// (OAC) + a bucket policy scoped to this distribution's ARN. Nothing can hit the
// S3 URL directly.
//
// Two behaviours, matching the app's serving model (originals/* is never
// served at all — see the bucket policy below):
//   - profile_image/* and team_logo/* → PUBLIC (no trusted key group). Cacheable,
//     shareable, cheap; these images aren't secret.
//   - match_header/*                   → SIGNED (trusted key group). The service
//     mints a short-lived signed URL at read time, so future per-match visibility
//     (e.g. followers-only) is enforced there without changing the upload path.
//
// A custom domain would need an ACM cert in us-east-1; we use the default
// *.cloudfront.net domain for now and expose it to the app as AGON_ASSETS_CDN_URL.

// CloudFront key pair for signed URLs. The PRIVATE half is handed to the service
// (via the k8s secret) to sign match-header URLs; the PUBLIC half is uploaded to
// CloudFront as a public key and referenced by a key group. Generated in-stack so
// the whole pair lives in Pulumi state (encrypted), like the JWT test key.
const assetSigningKey = new tls.PrivateKey("agon-assets-signing", {
	algorithm: "RSA",
	rsaBits: 2048,
});

const assetPublicKey = new aws.cloudfront.PublicKey("agon-assets", {
	name: `agon-assets-${pulumi.getStack()}`,
	comment: "Signs match-header asset URLs",
	encodedKey: assetSigningKey.publicKeyPem,
});

const assetKeyGroup = new aws.cloudfront.KeyGroup("agon-assets", {
	name: `agon-assets-${pulumi.getStack()}`,
	items: [assetPublicKey.id],
});

// OAC: lets CloudFront sign its origin requests to S3 with SigV4, so the bucket
// can trust "requests from this distribution" without being public.
const assetOac = new aws.cloudfront.OriginAccessControl("agon-assets", {
	name: `agon-assets-${pulumi.getStack()}`,
	originAccessControlOriginType: "s3",
	signingBehavior: "always",
	signingProtocol: "sigv4",
});

// Browser caching for the public images. The TTLs on the cache behaviour only
// govern CloudFront's edge cache; the browser follows the response's
// Cache-Control, which S3 objects don't carry, so without this every page load
// re-fetches each avatar. Safe to cache long: every upload mints a new asset id
// (`<purpose>/<id>`), so a changed profile/team image is a new URL, never new
// bytes at an old one.
const publicAssetHeaders = new aws.cloudfront.ResponseHeadersPolicy("agon-assets-public", {
	name: `agon-assets-public-${pulumi.getStack()}`,
	comment: "Browser cache headers for public profile/team images",
	customHeadersConfig: {
		items: [{
			header: "Cache-Control",
			value: "public, max-age=2592000, immutable",
			override: true,
		}],
	},
});

const assetsCdn = new aws.cloudfront.Distribution("agon-assets", {
	enabled: true,
	comment: `agon assets (${pulumi.getStack()})`,
	// Assets are immutable (content-addressed by asset id), so cache hard.
	defaultRootObject: "",
	origins: [{
		originId: "assets-s3",
		domainName: assetsBucket.bucketRegionalDomainName,
		originAccessControlId: assetOac.id,
	}],
	// Default behaviour = public (covers profile_image/* and team_image/*).
	defaultCacheBehavior: {
		targetOriginId: "assets-s3",
		viewerProtocolPolicy: "redirect-to-https",
		allowedMethods: ["GET", "HEAD"],
		cachedMethods: ["GET", "HEAD"],
		compress: true,
		responseHeadersPolicyId: publicAssetHeaders.id,
		forwardedValues: {
			queryString: false,
			cookies: { forward: "none" },
		},
		minTtl: 0,
		defaultTtl: 86400,
		maxTtl: 31536000,
	},
	// match_header/* = signed: only requests bearing a valid signature from the
	// key group are served.
	orderedCacheBehaviors: [{
		pathPattern: "match_header/*",
		targetOriginId: "assets-s3",
		viewerProtocolPolicy: "redirect-to-https",
		allowedMethods: ["GET", "HEAD"],
		cachedMethods: ["GET", "HEAD"],
		compress: true,
		trustedKeyGroups: [assetKeyGroup.id],
		forwardedValues: {
			queryString: false,
			cookies: { forward: "none" },
		},
		minTtl: 0,
		defaultTtl: 3600,
		maxTtl: 86400,
	}],
	restrictions: {
		geoRestriction: { restrictionType: "none" },
	},
	viewerCertificate: {
		cloudfrontDefaultCertificate: true,
	},
	priceClass: "PriceClass_100",
});

// Bucket policy: allow ONLY this distribution to read objects (OAC principal +
// SourceArn condition). This is what keeps the bucket private while CloudFront
// serves it. Uploaded originals (`originals/*`) are denied even to CloudFront:
// they still carry their EXIF/XMP metadata (GPS location etc.) at full size.
// The worker reads them with the app credentials and writes the resized,
// metadata-free variants under `{purpose}/{id}/`, which are what's served.
new aws.s3.BucketPolicy("agon-assets-cloudfront", {
	bucket: assetsBucket.id,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [{
			Sid: "AllowCloudFrontRead",
			Effect: "Allow",
			Principal: { Service: "cloudfront.amazonaws.com" },
			Action: "s3:GetObject",
			Resource: pulumi.interpolate`${assetsBucket.arn}/*`,
			Condition: {
				StringEquals: { "AWS:SourceArn": assetsCdn.arn },
			},
		}, {
			Sid: "DenyCloudFrontOriginals",
			Effect: "Deny",
			Principal: { Service: "cloudfront.amazonaws.com" },
			Action: "s3:GetObject",
			Resource: pulumi.interpolate`${assetsBucket.arn}/originals/*`,
		}],
	}),
});

// The base serving URL handed to the service/worker. The service builds public
// URLs and signs match-header URLs against this; the worker stores the canonical
// URL on an asset when it uploads.
const assetsCdnUrl = pulumi.interpolate`https://${assetsCdn.domainName}`;

// ── Asset events: S3 → EventBridge → SQS → agon_worker ──────────────────────
// On "Object Created" in the assets bucket, EventBridge routes the event to a
// dedicated SQS queue the worker long-polls; the worker flips the asset to
// Uploaded. Separate from the DynamoDB-stream events queue (different message
// shape and failure domain).
const assetEventsDlq = new aws.sqs.Queue("agon-asset-events-dlq", {
	name: `agon-asset-events-dlq-${pulumi.getStack()}`,
	messageRetentionSeconds: 1209600, // 14 days.
});

const assetEventsQueue = new aws.sqs.Queue("agon-asset-events", {
	name: `agon-asset-events-${pulumi.getStack()}`,
	visibilityTimeoutSeconds: 60,
	messageRetentionSeconds: 345600, // 4 days.
	redrivePolicy: pulumi.jsonStringify({
		deadLetterTargetArn: assetEventsDlq.arn,
		maxReceiveCount: 5,
	}),
});

// EventBridge rule matching S3 object-created events for this bucket only.
const assetEventsRule = new aws.cloudwatch.EventRule("agon-asset-events", {
	name: `agon-asset-events-${pulumi.getStack()}`,
	description: "S3 object-created in the assets bucket → asset events queue",
	eventPattern: assetsBucket.bucket.apply(name => JSON.stringify({
		source: ["aws.s3"],
		"detail-type": ["Object Created"],
		detail: { bucket: { name: [name] } },
	})),
});

new aws.cloudwatch.EventTarget("agon-asset-events", {
	rule: assetEventsRule.name,
	arn: assetEventsQueue.arn,
});

// Allow EventBridge to send matched events to the queue.
new aws.sqs.QueuePolicy("agon-asset-events", {
	queueUrl: assetEventsQueue.id,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [{
			Sid: "AllowEventBridge",
			Effect: "Allow",
			Principal: { Service: "events.amazonaws.com" },
			Action: "sqs:SendMessage",
			Resource: assetEventsQueue.arn,
			Condition: { ArnEquals: { "aws:SourceArn": assetEventsRule.arn } },
		}],
	}),
});

// The worker consumes this queue too (in addition to the main events queue).
new aws.iam.UserPolicy("agon-app-asset-events-sqs", {
	user: appAwsUser.name,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [{
			Sid: "ConsumeAssetEventsQueue",
			Effect: "Allow",
			Action: [
				"sqs:ReceiveMessage",
				"sqs:DeleteMessage",
				"sqs:GetQueueAttributes",
			],
			Resource: [assetEventsQueue.arn],
		}],
	}),
});


// ───────────────────────────────────────────────────────────────────────────
// Async pipeline: DynamoDB Streams → EventBridge Pipe → SQS → agon_worker
// Every committed write is captured off the table's stream and delivered to a
// durable SQS queue that the self-hosted worker long-polls. This is the
// at-least-once guarantee (see docs/async-design.md §2/§3). The Pipe transforms
// each raw stream record into the thin `{event, pk, sk}` envelope the worker
// consumes, so the worker never sees the raw stream wire format (§12.3).
// ───────────────────────────────────────────────────────────────────────────

// Dead-letter queue for messages that repeatedly fail processing, so a poison
// message can't block the main queue forever.
const eventsDlq = new aws.sqs.Queue("agon-events-dlq", {
	name: `agon-events-dlq-${pulumi.getStack()}`,
	messageRetentionSeconds: 1209600, // 14 days — max, for inspection.
});

// The main events queue the worker long-polls. Visibility timeout matches the
// worker's per-message processing budget; failures redeliver after it elapses.
const eventsQueue = new aws.sqs.Queue("agon-events", {
	name: `agon-events-${pulumi.getStack()}`,
	visibilityTimeoutSeconds: 60,
	messageRetentionSeconds: 345600, // 4 days.
	redrivePolicy: pulumi.jsonStringify({
		deadLetterTargetArn: eventsDlq.arn,
		maxReceiveCount: 5,
	}),
});

// The worker needs to consume the queue (in addition to the DynamoDB perms it
// already has via the shared app user).
new aws.iam.UserPolicy("agon-app-sqs", {
	user: appAwsUser.name,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [
			{
				Sid: "ConsumeEventsQueue",
				Effect: "Allow",
				Action: [
					"sqs:ReceiveMessage",
					"sqs:DeleteMessage",
					"sqs:GetQueueAttributes",
				],
				Resource: [eventsQueue.arn],
			},
		],
	}),
});

// Role assumed by the EventBridge Pipe: read the DynamoDB stream, write to SQS.
const pipeRole = new aws.iam.Role("agon-pipe-role", {
	name: `agon-pipe-${pulumi.getStack()}`,
	assumeRolePolicy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [
			{
				Effect: "Allow",
				Principal: { Service: "pipes.amazonaws.com" },
				Action: "sts:AssumeRole",
			},
		],
	}),
});

new aws.iam.RolePolicy("agon-pipe-policy", {
	role: pipeRole.id,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [
			{
				Sid: "ReadStream",
				Effect: "Allow",
				Action: [
					"dynamodb:DescribeStream",
					"dynamodb:GetRecords",
					"dynamodb:GetShardIterator",
					"dynamodb:ListStreams",
				],
				Resource: [dynamoTable.streamArn],
			},
			{
				Sid: "WriteQueue",
				Effect: "Allow",
				Action: ["sqs:SendMessage"],
				Resource: [eventsQueue.arn],
			},
		],
	}),
});

// ── Fanned-out actions: one shared queue, independent of the events queue
// ───────────────────────────────────────────────────────────────────────────
// The main consumer no longer runs index/notify/push/stats/tournament/rating/
// opensearch-sync inline for a stream event: it fans the same envelope out
// into one message per action onto this queue instead (see
// `agon_worker::action_consumer`), so a failure in one handler only
// redelivers that handler's own message, never its neighbours'. One timeout
// for every action, OpenSearch sync included: 3 attempts at a 10-minute
// visibility timeout is ~30 minutes of tolerance before a message moves to
// the DLQ for a human to look at — plenty for a blip in any of these, and
// every handler here is async background work with nothing waiting on it
// synchronously, so a slower retry on failure costs nothing real. (We
// previously split OpenSearch onto its own queue for a shorter window on
// the rest; that bought no actual benefit, so it's gone — see
// docs/opensearch.md.) The worker is both producer and consumer.
const actionsDlq = new aws.sqs.Queue("agon-actions-dlq", {
	name: `agon-actions-dlq-${pulumi.getStack()}`,
	messageRetentionSeconds: 1209600, // 14 days — max, for inspection.
});

const actionsQueue = new aws.sqs.Queue("agon-actions", {
	name: `agon-actions-${pulumi.getStack()}`,
	visibilityTimeoutSeconds: 600,
	messageRetentionSeconds: 345600, // 4 days.
	redrivePolicy: pulumi.jsonStringify({
		deadLetterTargetArn: actionsDlq.arn,
		maxReceiveCount: 3,
	}),
});

new aws.iam.UserPolicy("agon-app-actions-sqs", {
	user: appAwsUser.name,
	policy: pulumi.jsonStringify({
		Version: "2012-10-17",
		Statement: [{
			Sid: "UseActionsQueue",
			Effect: "Allow",
			Action: [
				"sqs:SendMessage",
				"sqs:ReceiveMessage",
				"sqs:DeleteMessage",
				"sqs:GetQueueAttributes",
			],
			Resource: [actionsQueue.arn],
		}],
	}),
});

// The Pipe: stream source → SQS target, transforming each record into the
// worker's envelope. The `event`/`pk`/`sk` values are strings (quoted); the
// `old_image`/`new_image` values are whole DynamoDB item objects, so their
// placeholders are UNQUOTED (EventBridge emits the nested JSON object, and adds
// quotes only around string placeholders — see the input-transform docs). The
// table stream is NEW_AND_OLD_IMAGES, so both images are available.
//
// Absent paths are omitted from the output, so an INSERT (no OldImage) or a
// REMOVE (no NewImage) simply drops that field — the worker treats it as None.
// Images are in raw DynamoDB attribute-value shape ({"S":"..."} etc.); the
// worker uses them opportunistically (e.g. detecting a status transition) and
// otherwise re-reads current state from the table.
new aws.pipes.Pipe("agon-events-pipe", {
	name: `agon-events-${pulumi.getStack()}`,
	roleArn: pipeRole.arn,
	source: dynamoTable.streamArn,
	sourceParameters: {
		dynamodbStreamParameters: {
			startingPosition: "LATEST",
			batchSize: 10,
			maximumRetryAttempts: 3,
		},
	},
	target: eventsQueue.arn,
	targetParameters: {
		inputTemplate: '{"event": "<$.eventName>", "pk": "<$.dynamodb.Keys.PK.S>", "sk": "<$.dynamodb.Keys.SK.S>", "old_image": <$.dynamodb.OldImage>, "new_image": <$.dynamodb.NewImage>}',
	},
});

const appAwsAccessKey = new aws.iam.AccessKey("agon-app", {
	user: appAwsUser.name,
});

// AWS creds + table name + queue URL for the service and worker as a k8s
// secret, injected into the deployment envs below.
const awsSecret = new k8s.core.v1.Secret("aws-credentials", {
	metadata: { name: "aws-credentials", namespace: "default" },
	type: "Opaque",
	stringData: {
		AWS_ACCESS_KEY_ID: appAwsAccessKey.id,
		AWS_SECRET_ACCESS_KEY: appAwsAccessKey.secret,
		AWS_REGION: awsRegion,
		AGON_TABLE_NAME: dynamoTable.name,
		AGON_ASSETS_BUCKET: assetsBucket.bucket,
		AGON_ASSETS_CDN_URL: assetsCdnUrl,
		AGON_EVENTS_QUEUE_URL: eventsQueue.url,
		AGON_ASSET_EVENTS_QUEUE_URL: assetEventsQueue.url,
		AGON_ACTIONS_QUEUE_URL: actionsQueue.url,
		// CloudFront signed-URL key pair for match-header serving. The service
		// signs with the private half; the id names the public key CloudFront trusts.
		AGON_CLOUDFRONT_KEY_PAIR_ID: assetPublicKey.id,
		AGON_CLOUDFRONT_PRIVATE_KEY: assetSigningKey.privateKeyPem,
	},
}, { provider: k8sProvider });

// ── JWT auth (asymmetric) ────────────────────────────────────────────────────
// The service verifies tokens against public keys only — no shared secret:
//   - `supabaseJwksUrl`: Supabase's JWKS endpoint (real user tokens).
//   - `agonStaticJwks`:  a static JWK set trusting the integration-test signing
//                        key (public half). Public → plain config, not secret.
// The matching PRIVATE test key is the one real secret; it's stored encrypted in
// Pulumi (`agonTestJwtPrivateKey`) so the whole keypair lives in one place, and
// exported below for the CI test job to sign with. Rotate both together.
//   pulumi config set supabaseJwksUrl https://<project>.supabase.co/auth/v1/.well-known/jwks.json
//   pulumi config set agonStaticJwks '{"keys":[...]}'
//   pulumi config set --secret agonTestJwtPrivateKey "$(cat test_ec_pkcs8.pem)"
export const agonTestJwtPrivateKey = config.requireSecret("agonTestJwtPrivateKey");

// Device pairing (Garmin watch, ...) — same shape as the test key above, but
// this keypair is what the *service itself* uses at runtime (unlike the test
// key, which only a CI job signs with): `DeviceTokenSigner` mints device
// tokens with the private half, and `JwtVerifier` trusts them back via the
// public half in `AGON_DEVICE_JWKS` — see agon_service/src/auth.rs and
// docs/garmin-live-scoring.md. `requireSecret` (not `getSecret`) is
// deliberate: `DeviceTokenSigner::from_env()` already treats an unset
// private key as "pairing simply isn't available on this deployment" rather
// than an error, but once a stack means to offer pairing at all, failing
// `pulumi up` on a half-configured keypair (JWKS set, private key
// forgotten, or vice versa) beats silently deploying it broken.
//   pulumi config set agonDeviceJwks '{"keys":[...]}'
//   pulumi config set --secret agonDeviceJwtPrivateKey "$(cat device_ec_pkcs8.pem)"
export const agonDeviceJwtPrivateKey = config.requireSecret("agonDeviceJwtPrivateKey");

// "Connect YouTube" (agon_service/src/youtube.rs) — a Google OAuth2 client
// (Web application type) plus the AES-256-GCM key that encrypts stored
// refresh tokens at rest. The OAuth client secret uses `requireSecret`/
// `require` (not the `get*` variants), same reasoning as the device-pairing
// keypair above: the *service* still treats an unset env var as "feature
// unavailable" rather than an error (`GoogleOAuthConfig::from_env`), but
// once a stack means to offer this, a half-configured deployment should
// fail `pulumi up`, not silently ship broken. The redirect URI isn't its
// own config value — it's always `${agonUiUrl}/settings/youtube` (the
// `agon_ui` page that exchanges Google's redirect, see youtube.rs's module
// doc comment), so there's nothing to keep in sync by hand.
//   pulumi config set googleOauthClientId <client id>
//   pulumi config set --secret googleOauthClientSecret <client secret>
//
// The encryption key, unlike the OAuth client, has no reason to exist
// outside Pulumi state — nothing external needs a copy, same reasoning as
// `assetSigningKey` below. Generated in-stack instead of by hand.
const youtubeTokenKey = new random.RandomBytes("agon-youtube-token-key", {
	length: 32,
});
export const googleOauthClientId = config.require("googleOauthClientId");
export const googleOauthClientSecret = config.requireSecret("googleOauthClientSecret");
export const agonYoutubeTokenKey = youtubeTokenKey.base64;

// ── UI e2e test account ──────────────────────────────────────────────────────
// The fixed Supabase user the UI e2e suite (agon_ui/e2e) logs in as through the
// real login form — a real Supabase account, not a locally-trusted key, so it
// has to be created once by hand (Supabase dashboard or admin API — see
// agon_ui/e2e/README.md#provisioning-the-test-user). Its credentials live here
// (not a GitHub secret) for the same reason as `agonTestJwtPrivateKey` above:
// one encrypted source of truth that CI reads live via `pulumi config get`
// (see .github/workflows/test-ui-e2e.yml), rather than a value duplicated
// between two secret stores that can drift out of sync.
//   pulumi config set e2eTestEmail agon-e2e-bot@example.com
//   pulumi config set --secret e2eTestPassword '<a real password>'
export const e2eTestEmail = config.require("e2eTestEmail");
export const e2eTestPassword = config.requireSecret("e2eTestPassword");

// ───────────────────────────────────────────────────────────────────────────
// OpenSearch: search + stats store
// Single node, in-cluster only (no ingress), so the security
// plugin is off. The worker keeps it in sync off the DynamoDB stream and the API
// reads it for every search endpoint. DynamoDB stays the source of truth, so the
// index can always be rebuilt with `agon_worker backfill-opensearch`
// (see docs/opensearch.md).
//
// Always deployed. Memory: ~1 GB heap, ~2 GB resident.
// ───────────────────────────────────────────────────────────────────────────
const opensearchPvc = new k8s.core.v1.PersistentVolumeClaim("opensearch-data", {
	metadata: { name: "opensearch-data", namespace: "default" },
	spec: {
		accessModes: ["ReadWriteOnce"],
		resources: { requests: { storage: config.get("opensearchStorage") ?? "10Gi" } },
	},
}, { provider: k8sProvider });

const opensearchLabels = { app: "opensearch" };
new k8s.apps.v1.Deployment("opensearch-deployment", {
	metadata: { name: "opensearch" },
	spec: {
		selector: { matchLabels: opensearchLabels },
		replicas: 1,
		// One RWO volume: never run two pods against it.
		strategy: { type: "Recreate" },
		template: {
			metadata: { labels: opensearchLabels },
			spec: {
				// The image runs as uid/gid 1000; let it own the volume.
				securityContext: { fsGroup: 1000 },
				containers: [
					{
						name: "opensearch",
						image: "opensearchproject/opensearch:2.18.0",
						ports: [{ containerPort: 9200 }],
						env: [
							{ name: "discovery.type", value: "single-node" },
							{ name: "DISABLE_SECURITY_PLUGIN", value: "true" },
							{ name: "DISABLE_INSTALL_DEMO_CONFIG", value: "true" },
							{ name: "OPENSEARCH_JAVA_OPTS", value: config.get("opensearchJavaOpts") ?? "-Xms1g -Xmx1g" },
						],
						resources: {
							requests: { memory: "1536Mi", cpu: "250m" },
							limits: { memory: "2560Mi" },
						},
						volumeMounts: [{ name: "data", mountPath: "/usr/share/opensearch/data" }],
						readinessProbe: {
							httpGet: { path: "/_cluster/health?local=true", port: 9200 },
							initialDelaySeconds: 20,
							periodSeconds: 10,
						},
						livenessProbe: {
							tcpSocket: { port: 9200 },
							initialDelaySeconds: 60,
							periodSeconds: 20,
						},
					},
				],
				volumes: [
					{ name: "data", persistentVolumeClaim: { claimName: opensearchPvc.metadata.name } },
				],
			},
		},
	},
}, { provider: k8sProvider, dependsOn: [opensearchSysctl] });

const opensearchService = new k8s.core.v1.Service("opensearch-service", {
	metadata: { name: "opensearch" },
	spec: {
		selector: opensearchLabels,
		ports: [{ name: "http", port: 9200, targetPort: 9200 }],
	},
}, { provider: k8sProvider });

const opensearchUrl = opensearchService.metadata.name.apply(name => `http://${name}:9200`);


// ───────────────────────────────────────────────────────────────────────────
// GCP: Firebase Cloud Messaging (push notifications)
//
// Reuses a GCP project already created manually — Pulumi does NOT create or
// own the project itself here, only resources inside it. Scoped per Pulumi
// stack via the `gcp:project` config below, so each stage can point at its
// own GCP project (keeping FCM/Firebase/Maps resources fully isolated, same
// as every other per-stage resource in this file) or, if you'd rather share
// one project across stages, at the same project id as another stack. There
// is no code-level assumption either way — but sharing a project means every
// resource below (fixed, non-stack-qualified names) is a singleton across
// whichever stacks point at it, so only apply this section from one of them;
// a second stack's `pulumi up` would fight the first over ownership of the
// same physical resources (Firebase attachment, the FCM service account,
// the Web App, the Maps key).
//
//   pulumi config set gcp:project agon   # defaults to "agon" if unset
//
// Needs ambient GCP credentials (e.g. `gcloud auth application-default
// login`, or `gcp:credentials` set to a service account key) with edit
// access on the target project — no project-creator/org/billing permissions
// required, since nothing here creates a project.
//
// The worker (agon_worker) is the only FCM consumer: device registration just
// writes to DynamoDB (see agon_service's /devices endpoints), and only the
// worker's push handler calls FCM to actually send.
// ───────────────────────────────────────────────────────────────────────────
const gcpConfig = new pulumi.Config("gcp");
const gcpProjectId = gcpConfig.get("project") ?? "agon";

const fcmApi = new gcp.projects.Service("fcm-api", {
	project: gcpProjectId,
	service: "fcm.googleapis.com",
	// Never let a `destroy` disable the API on the shared project — only
	// Pulumi's own resources here should be torn down.
	disableOnDestroy: false,
});

// "Connect YouTube" looks up the channel via the YouTube Data API
// (youtube.rs); without this enabled the lookup is a 403 and the connect
// fails with a 502 even though Google's consent succeeded.
const youtubeApi = new gcp.projects.Service("youtube-api", {
	project: gcpProjectId,
	service: "youtube.googleapis.com",
	disableOnDestroy: false,
});

const firebaseApi = new gcp.projects.Service("firebase-api", {
	project: gcpProjectId,
	service: "firebase.googleapis.com",
	disableOnDestroy: false,
});

// Attaches Firebase to the project. If "agon" already has Firebase attached
// (e.g. from prior manual clicking-around), this create may fail with
// "already exists" — `pulumi import` it instead in that case, one-time.
const firebaseProject = new gcp.firebase.Project("agon-firebase", {
	project: gcpProjectId,
}, { dependsOn: [firebaseApi] });

// Registers the PWA as a Firebase Web App, which is what the client SDK needs
// to request an FCM token. Future: gcp.firebase.AndroidApp / AppleApp once
// those clients exist — same project, no changes needed here.
const firebaseWebApp = new gcp.firebase.WebApp("agon-pwa", {
	project: gcpProjectId,
	displayName: "agon-pwa",
}, { dependsOn: [firebaseProject] });

// The Firebase JS SDK's init config (apiKey, authDomain, messagingSenderId,
// ...) for the PWA — fetched via a data source instead of copy-pasted from
// the console. Exported as a stack output the UI build can consume directly.
// NOT included: the VAPID key pair FCM's `getToken()` call needs — Google
// has never exposed an API for Web Push certificates (verified against the
// whole @pulumi/gcp package and the Terraform google provider; same
// Console-only gap as the OAuth client above). Generate that once,
// per project, at Console → Project Settings → Cloud Messaging → Web
// configuration → Generate key pair.
export const firebaseWebConfig = gcp.firebase.getWebAppConfigOutput({
	webAppId: firebaseWebApp.appId,
	project: gcpProjectId,
});

// ── Google Maps JS API key: Places Autocomplete on a match's location field ─
// Unlike the Firebase VAPID key pair above, a browser Maps key IS a normal,
// fully automatable GCP resource (`gcp.projects.ApiKey`) — restricted here to
// exactly the APIs the location field needs, and to this deployment's own
// origin, so it's useless if it ever leaks.
const mapsBackendApi = new gcp.projects.Service("maps-backend-api", {
	project: gcpProjectId,
	service: "maps-backend.googleapis.com",
	disableOnDestroy: false,
});

// "Places API (New)" — `LocationField` calls
// `AutocompleteSuggestion.fetchAutocompleteSuggestions`
// (see agon_ui/src/lib/googleMaps.ts), which needs this API enabled.
const placesApi = new gcp.projects.Service("places-api", {
	project: gcpProjectId,
	service: "places.googleapis.com",
	disableOnDestroy: false,
});

// Separate from the API targets above: this is the management API for
// creating/reading the key resource itself, not an API the key grants access
// to. Without it, `gcp.projects.ApiKey` create fails with "API Keys API has
// not been used in project ... or it is disabled".
const apiKeysApi = new gcp.projects.Service("apikeys-api", {
	project: gcpProjectId,
	service: "apikeys.googleapis.com",
	disableOnDestroy: false,
});

const googleMapsApiKey = new gcp.projects.ApiKey("agon-ui-maps-key", {
	project: gcpProjectId,
	displayName: "agon-ui-maps",
	restrictions: {
		apiTargets: [
			{ service: "maps-backend.googleapis.com" },
			{ service: "places.googleapis.com" },
		],
		browserKeyRestrictions: {
			allowedReferrers: [`${agonUiUrl}/*`],
		},
	},
}, { dependsOn: [mapsBackendApi, placesApi, apiKeysApi] });

// ── Supabase Google Auth: OAuth consent screen + client ─────────────────────
// Fully manual, per project — and NOT automatable at all right now, not even
// partially. This used to create the OAuth consent screen ("Brand") via
// `gcp.iap.Brand`, but that resource depends on the IAP OAuth Admin API,
// which Google shut down entirely in July 2025 (see
// https://docs.cloud.google.com/iap/docs/deprecations/migrate-oauth-client) —
// `gcp.iap.Brand`/`gcp.iap.Client` no longer function for anyone, regardless
// of billing/org status. There is currently no replacement API for
// programmatic OAuth consent screen or client creation outside the Console.
// One-time steps per project:
//   1. Console → APIs & Services → OAuth consent screen → configure the
//      support email + app name (this is the "Brand" — one per project,
//      permanent, can't be deleted via API or Console once created).
//   2. Console → APIs & Services → Credentials → Create Credentials →
//      OAuth client ID → Web application.
//   3. Authorized redirect URI: https://<supabase-project-ref>.supabase.co/auth/v1/callback
//   4. Paste the resulting Client ID + Secret into the Supabase dashboard
//      (Authentication → Providers → Google).

// The service account the worker authenticates as (FCM HTTP v1's OAuth2
// service-account flow). Scoped to exactly one role — sending messages — not
// general Firebase admin. Shared across stages for now (see the section
// comment above) — every stage's worker authenticates as this same identity.
const fcmServiceAccount = new gcp.serviceaccount.Account("agon-fcm-sender", {
	project: gcpProjectId,
	accountId: "agon-fcm-sender",
	displayName: "agon FCM sender",
}, { dependsOn: [firebaseApi] });

new gcp.projects.IAMMember("agon-fcm-sender-role", {
	project: gcpProjectId,
	role: "roles/firebasecloudmessaging.admin",
	member: pulumi.interpolate`serviceAccount:${fcmServiceAccount.email}`,
});

// The actual credential the worker signs its OAuth2 JWT bearer assertions
// with. Pulumi state holds it encrypted, same as the CloudFront signing key
// and the test JWT private key above.
const fcmServiceAccountKey = new gcp.serviceaccount.Key("agon-fcm-sender-key", {
	serviceAccountId: fcmServiceAccount.name,
});

// A standalone k8s Secret (not folded into
// `awsSecret`) so the FCM credential is separately rotatable. GCP returns the
// key already base64-encoded; decode it so the env var is the raw JSON the
// worker's `serde_json::from_str` expects.
const fcmSecret = new k8s.core.v1.Secret("fcm-credentials", {
	metadata: { name: "fcm-credentials", namespace: "default" },
	type: "Opaque",
	stringData: {
		AGON_FCM_SERVICE_ACCOUNT_JSON: fcmServiceAccountKey.privateKey.apply(
			key => Buffer.from(key, "base64").toString("utf8")),
	},
}, { provider: k8sProvider });


// ───────────────────────────────────────────────────────────────────────────
// Observability: LGTM stack (Loki, Grafana, Tempo, Mimir-less) + kube-prometheus
//
// Grafana is the single UI. Behind it:
//   * kube-prometheus-stack — Prometheus Operator (satisfies the CNPG
//     `enablePodMonitor` above), Prometheus, node-exporter, kube-state-metrics,
//     AND Grafana with datasources pre-provisioned.
//   * Loki  (single-binary, filesystem) — logs.
//   * Tempo (single-binary, filesystem) — traces.
//   * Alloy — one OTLP collector the apps push to; it fans out
//       traces  → Tempo, logs → Loki, metrics → Prometheus (remote-write).
//
// The apps push over OTLP/gRPC to `alloy.observability:4317`; only Alloy knows
// the individual backends, so swapping/scaling them never touches the Rust.
//
// ⚠️ Sizing: this whole stack runs on the single OVH VPS-3 node (12 GB). Every
// component below sets tight resource requests/limits and short retention. If
// the node starts OOMing, the first levers are bumping the node type or cutting
// retention further. See docs/observability.md.
// ───────────────────────────────────────────────────────────────────────────
const observabilityNs = new k8s.core.v1.Namespace("observability", {
	metadata: { name: "observability" },
}, { provider: k8sProvider });

const observabilityNamespace = observabilityNs.metadata.name;

// Grafana admin password, held as a stack secret:
//   pulumi config set --secret grafanaAdminPassword <password>
const grafanaAdminPassword = config.requireSecret("grafanaAdminPassword");

// kube-prometheus-stack: Prometheus Operator + Prometheus + Grafana + cluster
// metrics. Grafana datasources for Prometheus/Loki/Tempo are provisioned inline
// so the UI works out of the box, with trace↔log correlation wired between
// Tempo and Loki. Prometheus is given a remote-write receiver so Alloy can push
// the apps' OTLP metrics into it.
const kubePrometheusStack = new k8s.helm.v4.Chart("kube-prometheus-stack", {
	chart: "kube-prometheus-stack",
	version: "77.6.2",
	repositoryOpts: { repo: "https://prometheus-community.github.io/helm-charts" },
	namespace: observabilityNamespace,
	values: {
		// Watch ServiceMonitors/PodMonitors across all namespaces (CNPG's live
		// in the default namespace), not just those with the release's labels.
		prometheus: {
			prometheusSpec: {
				serviceMonitorSelectorNilUsesHelmValues: false,
				podMonitorSelectorNilUsesHelmValues: false,
				ruleSelectorNilUsesHelmValues: false,
				// Accept remote-write + OTLP from Alloy.
				enableRemoteWriteReceiver: true,
				enableFeatures: ["otlp-write-receiver"],
				retention: "7d",
				retentionSize: "6GB",
				resources: {
					requests: { cpu: "100m", memory: "400Mi" },
					limits: { memory: "900Mi" },
				},
				storageSpec: {
					volumeClaimTemplate: {
						spec: {
							accessModes: ["ReadWriteOnce"],
							resources: { requests: { storage: "8Gi" } },
						},
					},
				},
			},
		},
		// Trim the pieces that don't earn their memory on a single-node cluster.
		alertmanager: { enabled: false },
		// k3s runs these as static pods the operator can't scrape by default;
		// disabling the ServiceMonitors avoids noisy "down" targets. Re-enable
		// per-component with the right endpoints if you want control-plane metrics.
		kubeControllerManager: { enabled: false },
		kubeScheduler: { enabled: false },
		kubeProxy: { enabled: false },
		kubeEtcd: { enabled: false },
		prometheusOperator: {
			// The admission webhook (validates PrometheusRule/AlertmanagerConfig CRDs)
			// normally gets its TLS secret from the chart's Helm HOOK Jobs
			// (pre-install/post-install `admission-create`/`-patch`). Pulumi's
			// helm.v4.Chart does NOT run Helm hooks, so those Jobs never run and the
			// operator would hang forever mounting the missing
			// `kube-prometheus-stack-admission` secret. Instead of disabling the
			// webhook, we let cert-manager issue the cert — it creates a self-signed
			// Issuer + Certificate (CRs, not hooks), so there's no hook dependency and
			// CRD validation stays on. `patch` is the hook-Job path; keep it disabled.
			admissionWebhooks: {
				enabled: true,
				patch: { enabled: false },
				certManager: { enabled: true },
			},
			resources: {
				requests: { cpu: "50m", memory: "100Mi" },
				limits: { memory: "250Mi" },
			},
		},
		"kube-state-metrics": {
			resources: {
				requests: { cpu: "20m", memory: "48Mi" },
				limits: { memory: "128Mi" },
			},
		},
		"prometheus-node-exporter": {
			resources: {
				requests: { cpu: "20m", memory: "32Mi" },
				limits: { memory: "64Mi" },
			},
		},
		grafana: {
			adminPassword: grafanaAdminPassword,
			resources: {
				requests: { cpu: "50m", memory: "128Mi" },
				limits: { memory: "300Mi" },
			},
			// Persist dashboards/settings across restarts.
			persistence: { enabled: true, size: "1Gi" },
			// Datasources for the other two signals. Prometheus is added by the
			// chart itself; we add Loki + Tempo and wire correlation.
			additionalDataSources: [
				{
					name: "Loki",
					type: "loki",
					access: "proxy",
					url: "http://loki.observability:3100",
					jsonData: {
						// Turn a log line's trace id into a Tempo link.
						derivedFields: [
							{
								name: "trace_id",
								matcherRegex: "trace_id=(\\w+)",
								datasourceUid: "tempo",
								url: "$${__value.raw}",
							},
						],
					},
				},
				{
					name: "Tempo",
					uid: "tempo",
					type: "tempo",
					access: "proxy",
					url: "http://tempo.observability:3100",
					jsonData: {
						// Jump from a span to its logs in Loki.
						tracesToLogsV2: {
							datasourceUid: "loki",
							filterByTraceID: true,
						},
					},
				},
			],
		},
	},
	// The operator's admission webhook now gets its TLS cert from cert-manager
	// (see admissionWebhooks.certManager above), so cert-manager's CRDs + webhook
	// must be ready before this chart applies.
}, {
	provider: k8sProvider,
	dependsOn: [certManager],
	// Every `pulumi up` re-renders this chart, and two of its resources never
	// converge — each diff would otherwise churn on every deploy:
	//   * The Grafana PVC: the chart template omits `spec.volumeName`, but once
	//     Kubernetes binds the PVC it stamps the bound PV name into that IMMUTABLE
	//     field. Pulumi then sees desired(no volumeName) != live(bound) and, unable
	//     to patch an immutable field, REPLACES the PVC — deleting the underlying
	//     volume (reclaim policy Delete) and taking Grafana down with a 502 until it
	//     reprovisions. Ignoring `spec.volumeName` keeps the bound PVC in place.
	//   * The Grafana Role: the chart renders `rules: []`; the apiserver drops the
	//     empty field, so Pulumi perpetually diffs `+ rules: []`. Harmless, but noise.
	// Scope the ignore to just those two resources so real chart changes still apply.
	transforms: [(args) => {
		const ignore =
			args.type === "kubernetes:core/v1:PersistentVolumeClaim" &&
			args.name.includes("grafana")
				? ["spec.volumeName"]
				: args.type === "kubernetes:rbac.authorization.k8s.io/v1:Role" &&
						args.name.includes("grafana")
					? ["rules"]
					: undefined;
		return ignore
			? { props: args.props, opts: pulumi.mergeOptions(args.opts, { ignoreChanges: ignore }) }
			: undefined;
	}],
});

// Loki — single-binary, filesystem-backed. Enough for one node; not HA. The
// `test`/`lokiCanary` helpers and gateway are off to save resources.
const loki = new k8s.helm.v4.Chart("loki", {
	chart: "loki",
	version: "6.24.0",
	repositoryOpts: { repo: "https://grafana.github.io/helm-charts" },
	namespace: observabilityNamespace,
	values: {
		deploymentMode: "SingleBinary",
		loki: {
			auth_enabled: false,
			commonConfig: { replication_factor: 1 },
			storage: { type: "filesystem" },
			schemaConfig: {
				configs: [
					{
						from: "2024-01-01",
						store: "tsdb",
						object_store: "filesystem",
						schema: "v13",
						index: { prefix: "index_", period: "24h" },
					},
				],
			},
			// Drop logs older than ~3 days to bound disk on the small node.
			limits_config: { retention_period: "72h" },
		},
		singleBinary: {
			replicas: 1,
			persistence: { enabled: true, size: "5Gi" },
			resources: {
				requests: { cpu: "100m", memory: "128Mi" },
				limits: { memory: "400Mi" },
			},
		},
		// Single-binary mode: turn off all the distributed component deployments.
		backend: { replicas: 0 },
		read: { replicas: 0 },
		write: { replicas: 0 },
		gateway: { enabled: false },
		chunksCache: { enabled: false },
		resultsCache: { enabled: false },
		lokiCanary: { enabled: false },
		test: { enabled: false },
		monitoring: { selfMonitoring: { enabled: false }, lokiCanary: { enabled: false } },
	},
}, { provider: k8sProvider });

// Tempo — single-binary traces backend with the OTLP receiver enabled. Alloy
// forwards spans here; Grafana queries it on port 3100.
//
// The metrics-generator is left disabled. It was previously turned on with
// `overrides.defaults.metrics_generator.processors: ["local-blocks"]` to
// back TraceQL metrics (e.g. Grafana's Traces Drilldown overview panel), but
// this chart version's config template (see its embedded `config:` value)
// only reads `tempo.global_overrides`, not `tempo.overrides` — so that
// setting was silently dropped. With `metricsGenerator.enabled: true` alone,
// the template hardcodes the processor list to `service-graphs` +
// `span-metrics` instead (not `local-blocks`) and leaves
// `metrics_generator.remote_write` pointed at the chart's placeholder
// default, `http://prometheus.monitoring:9090/api/v1/write` — a
// service/namespace that doesn't exist in this cluster, so every remote
// write attempt failed. Running the (wrong, heavier) processors against a
// dead remote-write target on a single pod with a 512Mi limit is a likely
// source of the instability behind traces getting stuck loading in Grafana.
// Until this chart is upgraded to one that supports `local-blocks` via
// values, leave the generator off: rate()/quantile_over_time()/
// histogram_over_time() TraceQL queries will 500 with "empty ring", but
// plain trace search/lookup is unaffected.
//
// The 400Mi limit this landed with OOMKilled the pod into a permanent
// CrashLoopBackOff (steady-state usage, not just a startup spike — it kept
// dying every restart), which in turn times out every `pulumi up` on main
// waiting for the StatefulSet to become Ready. Disabling the metrics
// generator removed one source of memory pressure but wasn't enough on its
// own. Bumping the limit to 1Gi *also* wasn't enough — it OOMed again on
// the very next deploy, in roughly the same timeframe, so this isn't just a
// tight number: something (likely WAL/local-blocks replay backlog from
// ~36h of crash-looping) is driving memory well past 1Gi at startup. Going
// much higher while that's investigated, rather than guessing another
// slightly-bigger number.
const tempo = new k8s.helm.v4.Chart("tempo", {
	chart: "tempo",
	version: "1.18.2",
	repositoryOpts: { repo: "https://grafana.github.io/helm-charts" },
	namespace: observabilityNamespace,
	values: {
		tempo: {
			retention: "72h",
			storage: {
				trace: { backend: "local", local: { path: "/var/tempo/traces" } },
			},
			resources: {
				requests: { cpu: "100m", memory: "512Mi" },
				limits: { memory: "3Gi" },
			},
		},
		persistence: { enabled: true, size: "5Gi" },
	},
}, { provider: k8sProvider });

// Grafana Alloy — the single OTLP collector the apps push to. Receives OTLP on
// 4317 (gRPC) / 4318 (HTTP) and fans out: traces→Tempo, logs→Loki,
// metrics→Prometheus remote-write. Config is Alloy's River syntax.
const alloyConfig = `
otelcol.receiver.otlp "default" {
  grpc { endpoint = "0.0.0.0:4317" }
  http { endpoint = "0.0.0.0:4318" }

  output {
    metrics = [otelcol.processor.batch.default.input]
    logs    = [otelcol.processor.batch.default.input]
    traces  = [otelcol.processor.batch.default.input]
  }
}

otelcol.processor.batch "default" {
  output {
    metrics = [otelcol.exporter.prometheus.default.input]
    logs    = [otelcol.exporter.loki.default.input]
    traces  = [otelcol.exporter.otlp.tempo.input]
  }
}

// Traces → Tempo (OTLP gRPC on 4317, insecure in-cluster).
otelcol.exporter.otlp "tempo" {
  client {
    endpoint = "tempo.observability:4317"
    tls { insecure = true }
  }
}

// Logs → Loki (OTLP HTTP push endpoint).
otelcol.exporter.loki "default" {
  forward_to = [loki.write.default.receiver]
}
loki.write "default" {
  endpoint { url = "http://loki.observability:3100/loki/api/v1/push" }
}

// Metrics → Prometheus remote-write.
otelcol.exporter.prometheus "default" {
  forward_to = [prometheus.remote_write.default.receiver]
}
prometheus.remote_write "default" {
  endpoint { url = "http://kube-prometheus-stack-prometheus.observability:9090/api/v1/write" }
}
`;

const alloyConfigMap = new k8s.core.v1.ConfigMap("alloy-config", {
	metadata: { name: "alloy-config", namespace: observabilityNamespace },
	data: { "config.alloy": alloyConfig },
}, { provider: k8sProvider });

const alloy = new k8s.helm.v4.Chart("alloy", {
	chart: "alloy",
	version: "1.2.1",
	repositoryOpts: { repo: "https://grafana.github.io/helm-charts" },
	namespace: observabilityNamespace,
	values: {
		alloy: {
			configMap: { create: false, name: alloyConfigMap.metadata.name },
			// Expose the OTLP ports on the Alloy Service so the apps can reach it.
			extraPorts: [
				{ name: "otlp-grpc", port: 4317, targetPort: 4317, protocol: "TCP" },
				{ name: "otlp-http", port: 4318, targetPort: 4318, protocol: "TCP" },
			],
			resources: {
				requests: { cpu: "50m", memory: "128Mi" },
				limits: { memory: "300Mi" },
			},
		},
		// Single collector instance; no clustering / node-local agent needed.
		controller: { type: "deployment", replicas: 1 },
	},
}, { provider: k8sProvider, dependsOn: [loki, tempo, kubePrometheusStack] });

// The OTLP endpoint both apps push to. In-cluster gRPC on the Alloy Service.
const otlpEndpoint = "http://alloy.observability:4317";

// ── Grafana ingress ──────────────────────────────────────────────────────────
// Public TLS ingress at grafana.<stack>.get-agon.com, mirroring the agon /
// temporal ingresses. Grafana's Service is created by kube-prometheus-stack.
const grafanaDomain = `grafana.${baseDomain}`;
const grafanaServiceName = "kube-prometheus-stack-grafana";

new k8s.networking.v1.Ingress("grafana-ingress", {
	metadata: {
		namespace: "default",
		annotations: {
			"kubernetes.io/ingress.class": "nginx",
			"cert-manager.io/cluster-issuer": issuer.metadata.name,
		},
	},
	spec: {
		tls: [{ hosts: [grafanaDomain], secretName: "grafana-cert" }],
		rules: [{
			host: grafanaDomain,
			http: {
				paths: [{
					path: "/",
					pathType: "Prefix",
					backend: {
						// Grafana runs in the observability namespace; this ingress is
						// in default. An ExternalName service bridges the namespaces.
						service: { name: "grafana-proxy", port: { number: 80 } },
					},
				}],
			},
		}],
	},
}, { provider: k8sProvider, dependsOn: [ctrl, kubePrometheusStack] });

// Cross-namespace bridge: an ExternalName Service in `default` pointing at the
// Grafana Service in `observability`, so the ingress backend (which must live
// in the same namespace as the Ingress) can reach it.
new k8s.core.v1.Service("grafana-proxy", {
	metadata: { name: "grafana-proxy", namespace: "default" },
	spec: {
		type: "ExternalName",
		externalName: `${grafanaServiceName}.observability.svc.cluster.local`,
		// The Grafana Service in observability listens on port 80 (it maps 80→3000
		// internally). nginx-ingress dials the resolved ClusterIP on this port, so
		// it must be 80, not Grafana's container port 3000 — otherwise nginx hits
		// ClusterIP:3000, where nothing listens, and every request 504s.
		ports: [{ port: 80, targetPort: 80 }],
	},
}, { provider: k8sProvider });

export const grafanaUrl = `https://${grafanaDomain}`;

// ── Grafana dashboards ────────────────────────────────────────────────────────
// The kube-prometheus-stack Grafana runs a sidecar that auto-imports any
// ConfigMap in its namespace labelled `grafana_dashboard: "1"`. We ship
// the agon API (our custom request metrics). Metric names assume
// Alloy's prometheus exporter suffix conversion (dots→underscores, `_total` on
// counters, unit `_seconds` on the duration histogram).

// agon-service: request rate, error rate, and p50/p95 latency from the
// http.server.request.* instruments recorded in the request middleware.
const agonDashboard = {
	title: "Agon — API",
	uid: "agon-api",
	timezone: "browser",
	time: { from: "now-6h", to: "now" },
	panels: [
		{
			id: 1, title: "Request rate (req/s)", type: "timeseries",
			gridPos: { h: 8, w: 12, x: 0, y: 0 },
			targets: [{
				expr: "sum by (http_response_status_code) (rate(http_server_request_count_total{job=\"agon-service\"}[5m]))",
				legendFormat: "{{http_response_status_code}}",
			}],
		},
		{
			id: 2, title: "5xx error rate", type: "timeseries",
			gridPos: { h: 8, w: 12, x: 12, y: 0 },
			targets: [{
				expr: "sum(rate(http_server_request_count_total{http_response_status_code=~\"5..\"}[5m]))",
				legendFormat: "5xx",
			}],
		},
		{
			id: 3, title: "Latency p50 / p95 (s)", type: "timeseries",
			gridPos: { h: 8, w: 24, x: 0, y: 8 },
			targets: [
				{
					expr: "histogram_quantile(0.50, sum by (le) (rate(http_server_request_duration_seconds_bucket[5m])))",
					legendFormat: "p50",
				},
				{
					expr: "histogram_quantile(0.95, sum by (le) (rate(http_server_request_duration_seconds_bucket[5m])))",
					legendFormat: "p95",
				},
			],
		},
	],
	schemaVersion: 39,
};

new k8s.core.v1.ConfigMap("agon-dashboard", {
	metadata: {
		name: "agon-dashboard",
		namespace: observabilityNamespace,
		labels: { grafana_dashboard: "1" },
	},
	data: { "agon-api.json": JSON.stringify(agonDashboard) },
}, { provider: k8sProvider, dependsOn: [kubePrometheusStack] });

// Authorizer (staging only, see the Authorizer section at the end). The API
// trusts its tokens alongside Supabase's while users move over.
const authorizerEnabled = pulumi.getStack() === "staging";
const authorizerUrl = `https://auth.${baseDomain}`;
// `client_id` of the web app's login client, the one Authorizer seeds from
// `--client-id`. The API treats tokens issued to it as normal logins; any
// other client_id (e.g. a dynamically registered MCP client) is a third-party
// client restricted to the matches API.
const authorizerWebClientId = "agon-web";
// The MCP server's resource URL (`/mcp` on the API host).
const mcpResourceUrl = `${agonUiUrl}/mcp`;

const serviceAppLabels = { app: "agon" };
new k8s.apps.v1.Deployment("agon-deployment", {
	metadata: { name: "agon" },
	spec: {
		selector: { matchLabels: serviceAppLabels },
		replicas: 1,
		template: {
			metadata: { labels: serviceAppLabels },
			spec: {
				containers: [
					{
						name: "agon-service",
						image: config.get("agonServiceImage"),
						ports: [{ containerPort: 7000 }],
							envFrom: [{ secretRef: { name: awsSecret.metadata.name } }],
						env: [
							// JWT auth is asymmetric: the service verifies tokens against
							// Supabase's JWKS (real users) and a static JWK set (the test
							// signing key). No shared secret.
							{
								name: "SUPABASE_JWKS_URL",
								value: config.get("supabaseJwksUrl"),
							},
							{
								name: "AGON_STATIC_JWKS",
								value: config.get("agonStaticJwks"),
							},
							// Device pairing (Garmin watch, ...) — see the
							// agonDeviceJwtPrivateKey config declaration above and
							// agon_service/src/auth.rs's DeviceTokenSigner. Unlike the
							// test key above, the service itself holds the private half
							// (to mint device tokens), not just the public one (to
							// verify them).
							{
								name: "AGON_DEVICE_JWT_PRIVATE_KEY",
								value: agonDeviceJwtPrivateKey,
							},
							{
								name: "AGON_DEVICE_JWKS",
								value: config.get("agonDeviceJwks"),
							},
							// "Connect YouTube" — see the googleOauthClientId/
							// googleOauthClientSecret/agonYoutubeTokenKey config
							// declarations above.
							{
								name: "GOOGLE_OAUTH_CLIENT_ID",
								value: googleOauthClientId,
							},
							{
								name: "GOOGLE_OAUTH_CLIENT_SECRET",
								value: googleOauthClientSecret,
							},
							{
								name: "GOOGLE_OAUTH_REDIRECT_URI",
								value: `${agonUiUrl}/settings/youtube`,
							},
							{
								name: "AGON_YOUTUBE_TOKEN_KEY",
								value: agonYoutubeTokenKey,
							},
							// OpenSearch: required. The search endpoints, stats reads and
							// admin panel all read from here (see the OpenSearch section).
							{ name: "OPENSEARCH_URL", value: opensearchUrl },
							// Temporal connection, for `POST`/`GET /admin/opensearch/backfill`
							// (admin::BackfillClient) to start/query the `BackfillOpenSearch`
							// workflow that `agon-worker` actually runs. Same vars/values as
							// `agon-worker`'s own Temporal connection below — unlike the
							// worker, a failed connect here isn't fatal (see
							// `admin::backfill`'s doc comment): those two endpoints just
							// answer 503 instead.
							{ name: "TEMPORAL_ADDRESS", value: "temporal-frontend:7233" },
							{ name: "TEMPORAL_NAMESPACE", value: "default" },
							// OTLP export to the Alloy collector. Unset ⇒ stdout logs only.
							{ name: "OTEL_EXPORTER_OTLP_ENDPOINT", value: otlpEndpoint },
							{ name: "OTEL_SERVICE_NAME", value: "agon-service" },
							// The web app's public URL — share.rs's link-preview "unfurl"
							// pages (match/invite/join links) redirect a real visitor here
							// after rendering their OG tags server-side. Same var/value as
							// agon_worker's push-notification deep links below.
							{ name: "AGON_UI_URL", value: agonUiUrl },
							...(authorizerEnabled ? [
								{ name: "AUTHORIZER_JWKS_URL", value: `${authorizerUrl}/.well-known/jwks.json` },
								// Supabase tokens carry `authenticated`; Authorizer's
								// carry the client they were issued to, or the MCP
								// resource when the client asked for it.
								{ name: "AGON_JWT_AUDIENCE", value: ["authenticated", authorizerWebClientId, mcpResourceUrl].join(",") },
								{ name: "AGON_FIRST_PARTY_CLIENT_IDS", value: authorizerWebClientId },
								{ name: "AGON_OAUTH_ISSUER", value: authorizerUrl },
								// Where the API reaches Authorizer for the client
								// registration it relays (see `/oauth/register`).
								{ name: "AGON_AUTHORIZER_INTERNAL_URL", value: "http://authorizer.default.svc.cluster.local:8080" },
							] : []),
						]
					},
				],
			},
		},
	},
}, { provider: k8sProvider });

// ───────────────────────────────────────────────────────────────────────────
// agon_worker: async processing worker
// Long-polls the SQS events queue (fed by the EventBridge Pipe above) and fans
// each event out onto `agon-actions` — notifications, FCM push delivery,
// stats, tournament/rating updates, and OpenSearch syncing each run off their
// own fanned-out message (see agon_worker::action_consumer). Shares the
// aws-credentials secret (now carrying the queue URLs) plus the
// fcm-credentials secret above. No ingress — it only consumes SQS — but it
// does serve the Temporal SDK's own client/worker metrics (poll latency, task
// queue backlog, etc.) as Prometheus text on port 9090, scraped below.
// ───────────────────────────────────────────────────────────────────────────
const workerAppLabels = { app: "agon-worker" };
new k8s.apps.v1.Deployment("agon-worker-deployment", {
	metadata: { name: "agon-worker" },
	spec: {
		selector: { matchLabels: workerAppLabels },
		replicas: 1,
		template: {
			metadata: { labels: workerAppLabels },
			spec: {
				containers: [
					{
						name: "agon-worker",
						image: config.get("agonWorkerImage"),
						ports: [{ name: "metrics", containerPort: 9090 }],
						// AWS creds + table + queue URL come from the shared secret.
						envFrom: [{ secretRef: { name: awsSecret.metadata.name } }],
						env: [
							// FCM sender credential — only the worker calls FCM (device
							// registration itself is a plain DynamoDB write from agon_service).
							{
								name: "AGON_FCM_SERVICE_ACCOUNT_JSON",
								valueFrom: {
									secretKeyRef: {
										name: fcmSecret.metadata.name,
										key: "AGON_FCM_SERVICE_ACCOUNT_JSON",
									}
								},
							},
							// The UI's public URL, so push notifications can carry a full
							// deep-link (see handlers::push::push_link in agon_worker).
							{
								name: "AGON_UI_URL",
								value: agonUiUrl,
							},
							// Temporal connection. The SDK config loader reads these
							// (TEMPORAL_ADDRESS / TEMPORAL_NAMESPACE); it otherwise defaults to
							// http://localhost:7233, which would crash-loop the worker since a
							// failed connect is fatal (see agon_worker/src/main.rs).
							// `temporal-frontend` is the Helm chart gRPC frontend Service (7233);
							// `temporal-web` (used by the ingress) is the UI only.
							{ name: "TEMPORAL_ADDRESS", value: "temporal-frontend:7233" },
							{ name: "TEMPORAL_NAMESPACE", value: "default" },
							// OTLP export to the Alloy collector. Unset ⇒ stdout logs only.
							{ name: "OTEL_EXPORTER_OTLP_ENDPOINT", value: otlpEndpoint },
							{ name: "OTEL_SERVICE_NAME", value: "agon-worker" },
							// OpenSearch sync (see the OpenSearch section). Required.
							{ name: "OPENSEARCH_URL", value: opensearchUrl },
						],
					},
				],
			},
		},
	},
}, { provider: k8sProvider });

const workerMetricsService = new k8s.core.v1.Service("agon-worker-metrics", {
	metadata: { name: "agon-worker-metrics" },
	spec: {
		selector: workerAppLabels,
		ports: [{ name: "metrics", port: 9090, targetPort: "metrics" }],
	},
}, { provider: k8sProvider });

new k8s.apiextensions.CustomResource("agon-worker-servicemonitor", {
	apiVersion: "monitoring.coreos.com/v1",
	kind: "ServiceMonitor",
	metadata: { name: "agon-worker", namespace: "default" },
	spec: {
		selector: { matchLabels: workerAppLabels },
		endpoints: [{ port: "metrics", interval: "30s" }],
	},
}, { provider: k8sProvider, dependsOn: [kubePrometheusStack, workerMetricsService] });

const uiAppLabels = { app: "agon-ui" };
new k8s.apps.v1.Deployment("agon-ui-deployment", {
	metadata: { name: "agon-ui" },
	spec: {
		selector: { matchLabels: uiAppLabels },
		replicas: 1,
		template: {
			metadata: { labels: uiAppLabels },
			spec: {
				containers: [
					{
						name: "agon-ui",
						image: config.get("agonUiImage"),
						ports: [{ containerPort: 80 }],
						env: [
							{
								name: "VITE_SUPABASE_URL",
								value: config.get("supabaseUrl"),
							},
							{
								name: "VITE_SUPABASE_ANON_KEY",
								value: config.get("supabaseAnonKey"),
							},
							// Set `authorizerLogin` once the users have been imported
							// into Authorizer: the web app then signs in there instead of
							// Supabase.
							{
								name: "VITE_AUTHORIZER_URL",
								value: authorizerEnabled && config.getBoolean("authorizerLogin") ? authorizerUrl : "",
							},
							{
								name: "VITE_AUTHORIZER_CLIENT_ID",
								value: authorizerWebClientId,
							},
							// Firebase Web SDK config for push notifications — all
							// public/client-safe values, pulled straight from the
							// firebaseWebApp / firebaseWebConfig resources above rather
							// than copy-pasted, same spirit as the Supabase pair (just
							// not manual, since these ARE automatable).
							{
								name: "VITE_FIREBASE_API_KEY",
								value: firebaseWebConfig.apply(c => c.apiKey),
							},
							{
								name: "VITE_FIREBASE_AUTH_DOMAIN",
								value: firebaseWebConfig.apply(c => c.authDomain),
							},
							{
								name: "VITE_FIREBASE_PROJECT_ID",
								value: gcpProjectId,
							},
							{
								name: "VITE_FIREBASE_STORAGE_BUCKET",
								value: firebaseWebConfig.apply(c => c.storageBucket),
							},
							{
								name: "VITE_FIREBASE_MESSAGING_SENDER_ID",
								value: firebaseWebConfig.apply(c => c.messagingSenderId),
							},
							{
								name: "VITE_FIREBASE_APP_ID",
								value: firebaseWebApp.appId,
							},
							// The one piece that isn't automatable (see the VAPID-key
							// comment above firebaseWebConfig) — unset until someone
							// pastes it in via `pulumi config set firebaseVapidKey`, which
							// just leaves push notifications disabled client-side (see
							// isFirebaseConfigured in agon_ui/src/lib/firebase.ts).
							{
								name: "VITE_FIREBASE_VAPID_KEY",
								value: config.get("firebaseVapidKey"),
							},
							// Google Maps JS API key for Places Autocomplete on a match's
							// location field (see agon_ui/src/lib/googleMaps.ts) —
							// provisioned above via `gcp.projects.ApiKey`, restricted to
							// this deployment's own origin.
							{
								name: "VITE_GOOGLE_MAPS_API_KEY",
								value: googleMapsApiKey.keyString,
							},
							// PostHog (EU Cloud) usage analytics — see
							// agon_ui/src/lib/posthog.ts. Public/client-safe project API
							// key, same as the Firebase/Maps keys above. Not automatable
							// (no infra-provisioned PostHog project); set via
							// `pulumi config set posthogKey`/`posthogHost`. Unset leaves
							// analytics disabled client-side.
							{
								name: "VITE_POSTHOG_KEY",
								value: config.get("posthogKey"),
							},
							{
								name: "VITE_POSTHOG_HOST",
								value: config.get("posthogHost"),
							},
							// One PostHog project is shared across stacks — tag every
							// event with the stack name so staging/prod can be told
							// apart (see agon_ui/src/lib/posthog.ts).
							{
								name: "VITE_POSTHOG_ENVIRONMENT",
								value: pulumi.getStack(),
							},
						],
					},
				],
			},
		},
	},
}, { provider: k8sProvider });

const service = new k8s.core.v1.Service("agon-service", {
	metadata: { name: "agon" },
	spec: {
		selector: serviceAppLabels,
		ports: [{ port: 7000, targetPort: 7000 }],
	},
}, { provider: k8sProvider });

const uiService = new k8s.core.v1.Service("agon-ui-service", {
	metadata: { name: "agon-ui" },
	spec: {
		selector: uiAppLabels,
		ports: [{ port: 80, targetPort: 80 }],
	},
}, { provider: k8sProvider });

const fullDomain = uiHostname;

new k8s.networking.v1.Ingress("agon-ingress", {
	metadata: {
		namespace: "default",
		annotations: {
			"kubernetes.io/ingress.class": "nginx",
			"cert-manager.io/cluster-issuer": issuer.metadata.name,
		},
	},
	spec: {
		tls: [{
			hosts: [fullDomain],
			secretName: "agon-cert",
		}],
		rules: [{
			host: fullDomain,
			http: {
				paths: [
					{
						path: "/",
						pathType: "Prefix",
						backend: {
							service: {
								name: uiService.metadata.name,
								port: { number: 80 },
							},
						},
					},
				],
			},
		}],
	},
}, { provider: k8sProvider, dependsOn: [ctrl] });

new k8s.networking.v1.Ingress("agon-api-ingress", {
	metadata: {
		namespace: "default",
		annotations: {
			"kubernetes.io/ingress.class": "nginx",
			// No cluster-issuer annotation here: this ingress shares its TLS
			// secret (`agon-cert`) with `agon-ingress`, which carries it.
			// Annotating both makes cert-manager's ingress-shim reconcile the
			// same Certificate from two Ingresses.
			"nginx.ingress.kubernetes.io/rewrite-target": "/$2",
			"nginx.ingress.kubernetes.io/use-regex": "true",
		},
	},
	spec: {
		tls: [{
			hosts: [fullDomain],
			secretName: "agon-cert",
		}],
		rules: [{
			host: fullDomain,
			http: {
				paths: [
					{
						path: "/api(/|$)(.*)",
						pathType: "ImplementationSpecific",
						backend: {
							service: {
								name: service.metadata.name,
								port: { number: 7000 },
							},
						},
					},
				],
			},
		}],
	},
}, { provider: k8sProvider, dependsOn: [ctrl] });

// The MCP server and its OAuth discovery documents are served from the
// host root (not under /api), so clients find them at the URL the metadata
// advertises. No rewrite: the service routes these paths as they are.
new k8s.networking.v1.Ingress("agon-mcp-ingress", {
	metadata: {
		namespace: "default",
		annotations: {
			"kubernetes.io/ingress.class": "nginx",
			// Shares `agon-cert` with `agon-ingress`, see agon-api-ingress.
		},
	},
	spec: {
		tls: [{
			hosts: [fullDomain],
			secretName: "agon-cert",
		}],
		rules: [{
			host: fullDomain,
			http: {
				paths: [
					"/mcp",
					"/.well-known/oauth-protected-resource",
					"/.well-known/oauth-authorization-server",
					"/.well-known/openid-configuration",
				].map((path) => ({
					path,
					pathType: "Prefix",
					backend: {
						service: {
							name: service.metadata.name,
							port: { number: 7000 },
						},
					},
				})),
			},
		}],
	},
}, { provider: k8sProvider, dependsOn: [ctrl] });

export const temporalDomain = `temporal.${baseDomain}`;
const temporalIngress = new k8s.networking.v1.Ingress("temporal-ingress", {
	metadata: {
		namespace: "default",
		annotations: {
			"kubernetes.io/ingress.class": "nginx",
			"cert-manager.io/cluster-issuer": issuer.metadata.name,
		},
	},
	spec: {
		tls: [{
			hosts: [temporalDomain],
			secretName: "temporal-cert",
		}],
		rules: [{
			host: temporalDomain,
			http: {
				paths: [{
					path: "/",
					pathType: "Prefix",
					backend: {
						service: {
							name: "temporal-web",
							port: { number: 8080 },
						},
					},
				}],
			},
		}],
	},
}, { provider: k8sProvider, dependsOn: [ctrl] });

export const agonDomain = fullDomain;

// ── Authorizer (staging only) ────────────────────────────────────────────────
// https://github.com/authorizerdev/authorizer, the planned replacement for
// Supabase Auth. It is deployed alongside, nothing points at it yet: the API
// verifier, client registration and user migration come later.
//
// Persistence is DynamoDB. Authorizer creates and updates its own tables
// (`authorizer_*`, pay-per-request) on startup, so its IAM user is allowed
// table management on those names only. Its embedded OpenFGA cannot use
// DynamoDB, hence `--fga-store`. `memory` means permissions tuples are lost
// on restart; nothing uses them yet, so move to sqlite/postgres before they
// matter.
//
// The `authorizer_` table prefix is fixed by Authorizer, so two stacks in the
// same AWS account and region would share tables. That is why this is gated to
// staging until prod gets its own answer.
if (authorizerEnabled) {
	const authorizerDomain = `auth.${baseDomain}`;
	// 2.5.3-rc.1 is the first release with the DynamoDB session lookup fix
	// (authorizerdev/authorizer#979).
	const authorizerImage = config.get("authorizerImage") ?? "quay.io/authorizer/authorizer:2.5.3-rc.1";

	const authorizerAwsUser = new aws.iam.User("authorizer", {
		name: `authorizer-${pulumi.getStack()}`,
	});

	const authorizerTableArn = `arn:aws:dynamodb:${awsRegion}:*:table/authorizer_*`;
	new aws.iam.UserPolicy("authorizer-dynamodb", {
		user: authorizerAwsUser.name,
		policy: JSON.stringify({
			Version: "2012-10-17",
			Statement: [
				{
					Sid: "ManageOwnTables",
					Effect: "Allow",
					Action: [
						"dynamodb:CreateTable",
						"dynamodb:UpdateTable",
						"dynamodb:DescribeTable",
					],
					Resource: [authorizerTableArn],
				},
				{
					Sid: "TableCrud",
					Effect: "Allow",
					Action: [
						"dynamodb:GetItem",
						"dynamodb:BatchGetItem",
						"dynamodb:PutItem",
						"dynamodb:BatchWriteItem",
						"dynamodb:UpdateItem",
						"dynamodb:DeleteItem",
						"dynamodb:Query",
						"dynamodb:Scan",
						"dynamodb:TransactWriteItems",
						"dynamodb:TransactGetItems",
						"dynamodb:ConditionCheckItem",
					],
					Resource: [authorizerTableArn, `${authorizerTableArn}/index/*`],
				},
			],
		}),
	});

	const authorizerAccessKey = new aws.iam.AccessKey("authorizer", {
		user: authorizerAwsUser.name,
	});

	// Tokens are RS256, signed with a key generated here and kept in Pulumi
	// state, so the JWKS survives pod restarts.
	const authorizerJwtKey = new tls.PrivateKey("authorizer-jwt", {
		algorithm: "RSA",
		rsaBits: 2048,
	});
	const authorizerAdminSecret = new random.RandomPassword("authorizer-admin-secret", {
		length: 40,
		special: false,
	});
	// Decouples at-rest encryption (TOTP seeds) from the JWT key.
	const authorizerEncryptionKey = new random.RandomPassword("authorizer-encryption-key", {
		length: 40,
		special: false,
	});
	const authorizerClientSecret = new random.RandomPassword("authorizer-client-secret", {
		length: 40,
		special: false,
	});

	// Google sign-in is optional and turns on once its config is set:
	// `authorizerGoogleClientId` and the secret `authorizerGoogleClientSecret`,
	// with `${authorizerUrl}/oauth_callback/google` as an authorized redirect
	// URI on that OAuth client.
	const authorizerGoogleClientId = config.get("authorizerGoogleClientId");
	const authorizerGoogleClientSecret = config.getSecret("authorizerGoogleClientSecret");
	const googleEnabled = !!authorizerGoogleClientId && !!authorizerGoogleClientSecret;

	// Email (password reset) goes through Amazon SES, sending as the stack's
	// domain. Easy DKIM's three CNAMEs are created in Cloudflare, so the
	// identity verifies itself. SES starts in its sandbox, where it only
	// delivers to verified addresses until production access is requested in
	// the AWS console.
	const sesIdentity = new aws.sesv2.EmailIdentity("authorizer-ses-domain", {
		emailIdentity: baseDomain,
	});
	[0, 1, 2].forEach((i) => {
		const token = sesIdentity.dkimSigningAttributes.tokens.apply((tokens) => tokens![i]);
		new cloudflare.DnsRecord(`authorizer-ses-dkim-${i}`, {
			zoneId: cloudflareZoneId,
			name: pulumi.interpolate`${token}._domainkey.${baseDomain}`,
			type: "CNAME",
			content: pulumi.interpolate`${token}.dkim.amazonses.com`,
			ttl: 300,
			proxied: false,
		});
	});
	const sesSmtpUser = new aws.iam.User("authorizer-ses", {
		name: `authorizer-ses-${pulumi.getStack()}`,
	});
	new aws.iam.UserPolicy("authorizer-ses-send", {
		user: sesSmtpUser.name,
		policy: sesIdentity.arn.apply((arn) => JSON.stringify({
			Version: "2012-10-17",
			Statement: [{
				Effect: "Allow",
				Action: ["ses:SendRawEmail"],
				Resource: [arn],
			}],
		})),
	});
	const sesSmtpAccessKey = new aws.iam.AccessKey("authorizer-ses", {
		user: sesSmtpUser.name,
	});
	const authorizerSmtpHost = `email-smtp.${awsRegion}.amazonaws.com`;
	const authorizerSmtpUsername = sesSmtpAccessKey.id;
	const authorizerSmtpPassword = sesSmtpAccessKey.sesSmtpPasswordV4;
	const authorizerSmtpSender = `noreply@${baseDomain}`;

	const authorizerSecret = new k8s.core.v1.Secret("authorizer-config", {
		metadata: { name: "authorizer-config", namespace: "default" },
		type: "Opaque",
		stringData: {
			AWS_ACCESS_KEY_ID: authorizerAccessKey.id,
			AWS_SECRET_ACCESS_KEY: authorizerAccessKey.secret,
			ADMIN_SECRET: authorizerAdminSecret.result,
			ENCRYPTION_KEY: authorizerEncryptionKey.result,
			CLIENT_ID: authorizerWebClientId,
			CLIENT_SECRET: authorizerClientSecret.result,
			JWT_PRIVATE_KEY: authorizerJwtKey.privateKeyPem,
			JWT_PUBLIC_KEY: authorizerJwtKey.publicKeyPem,
			...(googleEnabled ? { GOOGLE_CLIENT_SECRET: authorizerGoogleClientSecret! } : {}),
			SMTP_USERNAME: authorizerSmtpUsername,
			SMTP_PASSWORD: authorizerSmtpPassword,
		},
	}, { provider: k8sProvider });

	const authorizerLabels = { app: "authorizer" };
	const secretEnv = (name: string) => ({
		name,
		valueFrom: { secretKeyRef: { name: "authorizer-config", key: name } },
	});
	new k8s.apps.v1.Deployment("authorizer-deployment", {
		metadata: { name: "authorizer" },
		spec: {
			selector: { matchLabels: authorizerLabels },
			// One replica: the in-memory FGA store is per process.
			replicas: 1,
			template: {
				metadata: { labels: authorizerLabels },
				spec: {
					containers: [{
						name: "authorizer",
						image: authorizerImage,
						// Authorizer takes flags only, so secrets come in as env vars
						// and are expanded into the args by Kubernetes.
						args: [
							"--env=production",
							`--url=${authorizerUrl}`,
							"--database-type=dynamodb",
							`--aws-region=${awsRegion}`,
							"--aws-access-key-id=$(AWS_ACCESS_KEY_ID)",
							"--aws-secret-access-key=$(AWS_SECRET_ACCESS_KEY)",
							"--fga-store=memory",
							"--admin-secret=$(ADMIN_SECRET)",
							"--encryption-key=$(ENCRYPTION_KEY)",
							// The web app's login client (a stable id: the API trusts it
							// as first party, see authorizerWebClientId).
							"--client-id=$(CLIENT_ID)",
							"--client-secret=$(CLIENT_SECRET)",
							// Only the web app and Authorizer's own pages (its hosted
							// login and consent screens call its GraphQL API from here)
							// may redirect back to or call it.
							`--allowed-origins=${agonUiUrl},${authorizerUrl}`,
							// MCP clients register themselves (RFC 7591). They are
							// public, self-asserted clients, so Authorizer always shows
							// a consent screen for them.
							"--enable-dynamic-client-registration",
							// Agon has no second-factor screens. With MFA on (the default)
							// a login answers "Proceed to mfa setup" instead of issuing
							// tokens, which the web app's own form can't complete.
							"--disable-mfa",
							"--jwt-type=RS256",
							"--jwt-private-key=$(JWT_PRIVATE_KEY)",
							"--jwt-public-key=$(JWT_PUBLIC_KEY)",
							"--http-port=8080",
							// Scraped from other pods, never exposed through the ingress.
							"--metrics-host=0.0.0.0",
							// The nginx ingress controller's pod network (k3s default
							// cluster CIDR), so rate limits and audit logs see real
							// client IPs.
							"--trusted-proxies=10.42.0.0/16",
							...(googleEnabled ? [
								`--google-client-id=${authorizerGoogleClientId}`,
								"--google-client-secret=$(GOOGLE_CLIENT_SECRET)",
							] : []),
							`--smtp-host=${authorizerSmtpHost}`,
							"--smtp-port=587",
							"--smtp-username=$(SMTP_USERNAME)",
							"--smtp-password=$(SMTP_PASSWORD)",
							`--smtp-sender-email=${authorizerSmtpSender}`,
							"--smtp-sender-name=Agon",
						],
						env: [
							secretEnv("AWS_ACCESS_KEY_ID"),
							secretEnv("AWS_SECRET_ACCESS_KEY"),
							secretEnv("ADMIN_SECRET"),
							secretEnv("ENCRYPTION_KEY"),
							secretEnv("CLIENT_ID"),
							secretEnv("CLIENT_SECRET"),
							secretEnv("JWT_PRIVATE_KEY"),
							secretEnv("JWT_PUBLIC_KEY"),
							...(googleEnabled ? [secretEnv("GOOGLE_CLIENT_SECRET")] : []),
							secretEnv("SMTP_USERNAME"),
							secretEnv("SMTP_PASSWORD"),
						],
						ports: [{ containerPort: 8080 }],
						readinessProbe: {
							httpGet: { path: "/healthz", port: 8080 },
							// First start creates the DynamoDB tables.
							initialDelaySeconds: 10,
							periodSeconds: 10,
						},
						livenessProbe: {
							httpGet: { path: "/healthz", port: 8080 },
							initialDelaySeconds: 60,
							periodSeconds: 30,
						},
					}],
				},
			},
		},
	}, { provider: k8sProvider, dependsOn: [authorizerSecret] });

	const authorizerService = new k8s.core.v1.Service("authorizer-service", {
		metadata: { name: "authorizer" },
		spec: {
			selector: authorizerLabels,
			ports: [{ port: 8080, targetPort: 8080 }],
		},
	}, { provider: k8sProvider });

	new k8s.networking.v1.Ingress("authorizer-ingress", {
		metadata: {
			namespace: "default",
			annotations: {
				"kubernetes.io/ingress.class": "nginx",
				"cert-manager.io/cluster-issuer": issuer.metadata.name,
			},
		},
		spec: {
			tls: [{ hosts: [authorizerDomain], secretName: "authorizer-cert" }],
			rules: [{
				host: authorizerDomain,
				http: {
					paths: [{
						path: "/",
						pathType: "Prefix",
						backend: { service: { name: authorizerService.metadata.name, port: { number: 8080 } } },
					}],
				},
			}],
		},
	}, { provider: k8sProvider, dependsOn: [ctrl] });

	// Dynamic client registration goes to the API first, which turns a request
	// for a confidential client into a public one (Authorizer refuses those) and
	// relays the rest to Authorizer. Everything else on this host is Authorizer.
	new k8s.networking.v1.Ingress("authorizer-register-ingress", {
		metadata: {
			namespace: "default",
			annotations: {
				"kubernetes.io/ingress.class": "nginx",
				// Shares `authorizer-cert` with `authorizer-ingress`, which carries
				// the cert-manager annotation.
			},
		},
		spec: {
			tls: [{ hosts: [authorizerDomain], secretName: "authorizer-cert" }],
			rules: [{
				host: authorizerDomain,
				http: {
					paths: [{
						path: "/oauth/register",
						pathType: "Exact",
						backend: { service: { name: service.metadata.name, port: { number: 7000 } } },
					}],
				},
			}],
		},
	}, { provider: k8sProvider, dependsOn: [ctrl] });

	module.exports.authorizerUrl = authorizerUrl;
	module.exports.authorizerAdminSecret = pulumi.secret(authorizerAdminSecret.result);
}
