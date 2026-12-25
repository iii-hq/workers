%% What happens in the broker while the worker runs.
V = <<"/">>,
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, V, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
Dlq = fun(Name) -> <<"iii.__fn_queue::", Name/binary, "::dlq.queue">> end,
%% The one active consumer of these queues is this one.
amqp_channel:call(Ch, {'basic.qos', 0, 1, false}),
[amqp_channel:subscribe(Ch, {'basic.consume', 0, Dlq(Name), Name, false, false, false, false, []}, spawn(fun() -> timer:sleep(infinity) end))
 || Name <- [<<"fxsingle">>, <<"fxgoes">>]],
Out = fun(Name) ->
    {ok, Q} = rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Dlq(Name))),
    case amqqueue:get_type(Q) of
        rabbit_quorum_queue -> {ok, {_, N}, _} = ra:leader_query(amqqueue:get_pid(Q), {rabbit_fifo, query_messages_checked_out, []}), N;
        _ -> [{_, N}] = rabbit_amqqueue:info(Q, [messages_unacknowledged]), N
    end
end,
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
%% The worker has two connections, and gets no third one until it looked at `fxlimit`.
rabbit_vhost_limit:set(V, [{<<"max-connections">>, 3}], <<"fx">>),
spawn(fun() ->
    Until(fun() -> Out(<<"fxlimit">>) > 0 end), Until(fun() -> Out(<<"fxlimit">>) =:= 0 end), rabbit_vhost_limit:clear(V, <<"fx">>)
end),
%% Low on memory after the first look at `fxlow`.
spawn(fun() ->
    Until(fun() -> Out(<<"fxlow">>) > 0 end), Until(fun() -> Out(<<"fxlow">>) =:= 0 end),
    vm_memory_monitor:set_vm_memory_high_watermark({absolute, 1000}), timer:sleep(4500),
    vm_memory_monitor:set_vm_memory_high_watermark(0.6)
end),
%% A queue stops and starts again while the worker waits for its next message.
spawn(fun() ->
    Until(fun() -> Out(<<"fxgoes">>) > 5 end), timer:sleep(5),
    {ok, Q} = rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Dlq(<<"fxgoes">>))), exit(amqqueue:get_pid(Q), kill)
end),
ok.
