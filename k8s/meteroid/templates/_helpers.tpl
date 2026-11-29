{{/*
Expand the name of the chart.
*/}}
{{- define "meteroid.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
*/}}
{{- define "meteroid.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "meteroid.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "meteroid.labels" -}}
helm.sh/chart: {{ include "meteroid.chart" . }}
{{ include "meteroid.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels
*/}}
{{- define "meteroid.selectorLabels" -}}
app.kubernetes.io/name: {{ include "meteroid.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}


 
{{/*
Create the name of the service account to use
*/}}
{{- define "meteroid.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
    {{ default (include "meteroid.fullname" .) .Values.serviceAccount.name }}
{{- else -}}
    {{ default "default" .Values.serviceAccount.name }}
{{- end -}}
{{- end -}}


{{/*
Get the secrets name
*/}}
{{- define "meteroid.secretsName" -}}
{{- .Values.global.secrets.existingSecretName | default (printf "%s-secrets" (include "meteroid.fullname" .)) -}}
{{- end }}

{{/*
Get Kafka address
*/}}
{{- define "meteroid.kafka.bootstrapServers" -}}
{{- required "global.kafka.bootstrapServers is required" .Values.global.kafka.bootstrapServers -}}
{{- end }}

{{/*
Get internal service URLs
*/}}
{{- define "meteroid.api.internalGrpcUrl" -}}
{{ include "meteroid.apiFullname" . }}:{{ .Values.api.service.ports.grpc }}
{{- end }}

{{- define "meteroid.metering.internalGrpcUrl" -}}
{{ include "meteroid.meteringFullname" . }}:{{ .Values.metering.service.ports.grpc }}
{{- end }}

{{- define "meteroid.kafka.internalUrl" -}}
{{ include "meteroid.fullname" . }}-kafka-kafka-bootstrap:9092
{{- end }}

{{/*
Component-specific helpers
*/}}

{{- define "meteroid.apiFullname" -}}
{{- printf "%s-api" (include "meteroid.fullname" .) -}}
{{- end }}

{{- define "meteroid.apiLabels" -}}
{{- include "meteroid.labels" . }}
app.kubernetes.io/component: api
{{- end }}

{{- define "meteroid.apiSelectorLabels" -}}
{{- include "meteroid.selectorLabels" . }}
app.kubernetes.io/component: api
{{- end }}

{{- define "meteroid.webFullname" -}}
{{- printf "%s-web" (include "meteroid.fullname" .) -}}
{{- end }}

{{- define "meteroid.webLabels" -}}
{{- include "meteroid.labels" . }}
app.kubernetes.io/component: web
{{- end }}

{{- define "meteroid.webSelectorLabels" -}}
{{- include "meteroid.selectorLabels" . }}
app.kubernetes.io/component: web
{{- end }}

{{- define "meteroid.meteringFullname" -}}
{{- printf "%s-metering" (include "meteroid.fullname" .) -}}
{{- end }}

{{- define "meteroid.meteringLabels" -}}
{{- include "meteroid.labels" . }}
app.kubernetes.io/component: metering
{{- end }}

{{- define "meteroid.meteringSelectorLabels" -}}
{{- include "meteroid.selectorLabels" . }}
app.kubernetes.io/component: metering
{{- end }}

{{- define "meteroid.workerFullname" -}}
{{- printf "%s-worker" (include "meteroid.fullname" .) -}}
{{- end }}

{{- define "meteroid.workerLabels" -}}
{{- include "meteroid.labels" . }}
app.kubernetes.io/component: worker
{{- end }}

{{- define "meteroid.workerSelectorLabels" -}}
{{- include "meteroid.selectorLabels" . }}
app.kubernetes.io/component: worker
{{- end }}

{{/*
A deployment's update strategy, from the component's `strategy` value: Recreate by default;
`rollingUpdate` settings apply to a RollingUpdate only.
*/}}
{{- define "meteroid.strategy" -}}
{{- $strategy := . | default dict -}}
{{- $type := $strategy.type | default "Recreate" -}}
{{- if not (has $type (list "Recreate" "RollingUpdate")) -}}
{{- fail (printf "strategy.type must be Recreate or RollingUpdate, not %q" $type) -}}
{{- end -}}
type: {{ $type }}
{{- if and (eq $type "RollingUpdate") $strategy.rollingUpdate }}
rollingUpdate:
  {{- toYaml $strategy.rollingUpdate | nindent 2 }}
{{- end }}
{{- end }}

{{/*
The worker's values: `worker`, overridden by the former `scheduler` key, read until 2.1.
*/}}
{{- define "meteroid.workerValues" -}}
{{- toYaml (mergeOverwrite (deepCopy .Values.worker) (deepCopy (.Values.scheduler | default dict))) }}
{{- end }}

{{/*
The edition: enterprise (the default) or oss
*/}}
{{- define "meteroid.edition" -}}
{{- $edition := .Values.edition | default "enterprise" -}}
{{- if not (has $edition (list "enterprise" "oss")) -}}
{{- fail (printf "edition must be enterprise or oss, not %q" $edition) -}}
{{- end -}}
{{- $edition -}}
{{- end }}

{{- define "meteroid.isEnterprise" -}}
{{- if eq (include "meteroid.edition" .) "enterprise" }}true{{ end -}}
{{- end }}

{{/*
A component's image: its `image.repository`, else the edition's image under `global.imageRegistry`.
Takes root, component and image.
*/}}
{{- define "meteroid.image" -}}
{{- $names := dict
  "enterprise" (dict "api" "meteroid-api" "worker" "meteroid-worker" "metering" "metering-api" "web" "meteroid-web")
  "oss" (dict "api" "meteroid-oss-api" "worker" "meteroid-oss-worker" "metering" "meteroid-oss-metering" "web" "meteroid-oss-web") }}
{{- $registry := .root.Values.global.imageRegistry | default "ghcr.io" | trimSuffix "/" }}
{{- $default := printf "%s/meteroid-oss/%s" $registry (index $names (include "meteroid.edition" .root) .component) }}
{{- printf "%s:%s" (.image.repository | default $default) (.image.tag | default .root.Chart.AppVersion | toString) }}
{{- end }}

{{/*
The pods' pull secrets: `global.imagePullSecrets`, then the former top-level `imagePullSecrets`.
Entries are names or `{name: ...}` maps.
*/}}
{{- define "meteroid.imagePullSecrets" -}}
{{- $secrets := list }}
{{- range concat (.Values.global.imagePullSecrets | default list) (.Values.imagePullSecrets | default list) }}
{{- $secrets = append $secrets (kindIs "string" . | ternary (dict "name" .) .) }}
{{- end }}
{{- with uniq $secrets }}
{{- toYaml . }}
{{- end }}
{{- end }}

{{/*
License settings, read by the Enterprise images only. Takes root, and licenseServer for the
components that refresh an online license.
*/}}
{{- define "meteroid.licenseEnv" -}}
{{- if include "meteroid.isEnterprise" .root }}
- name: LICENSE_KEY
  valueFrom:
    secretKeyRef:
      name: {{ include "meteroid.secretsName" .root }}
      key: license-key
      optional: true
{{- if and .licenseServer .root.Values.global.licenseServerUrl }}
- name: LICENSE_SERVER_URL
  value: {{ .root.Values.global.licenseServerUrl | quote }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Settings shared by the API and the worker
*/}}
{{- define "meteroid.settingsEnv" -}}
{{- with .Values.global.mfaIssuer }}
- name: METEROID_MFA_ISSUER
  value: {{ . | quote }}
{{- end }}
{{- $webhooks := .Values.global.webhooks | default dict }}
{{- $webhookEnv := dict
  "deliveryConcurrency" "WEBHOOK_DELIVERY_CONCURRENCY"
  "allowPrivateDestinations" "WEBHOOK_ALLOW_PRIVATE_DESTINATIONS"
  "egressProxyUrl" "WEBHOOK_EGRESS_PROXY_URL"
  "retentionDays" "WEBHOOK_RETENTION_DAYS"
  "ssoAllowPrivateDestinations" "EGRESS_ALLOW_PRIVATE_DESTINATIONS_SSO"
  "ssoUseProxy" "EGRESS_USE_PROXY_SSO" }}
{{- range $key, $name := $webhookEnv }}
{{- if and (hasKey $webhooks $key) (ne (toString (index $webhooks $key)) "") }}
- name: {{ $name }}
  value: {{ index $webhooks $key | quote }}
{{- end }}
{{- end }}
{{- end }}
